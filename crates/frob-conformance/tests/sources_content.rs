#![deny(unsafe_code)]

//! Content and integrity tests for `registries/sources.toml` (`frob.sources/1`).
//!
//! Module `public_engines` verifies `NAB-12` (Appendix H.3, first four topics):
//! 49 URLs, 12 unlocated documents (61 brackets -> 64 readings after the split rule),
//! exact plan-time mark counts, pinned incumbent versions, all 11 typed figures with
//! arithmetic pins, frozen plan-time marks comparison, fabricated-URL refusal, and
//! unit/hardware/uncertainty enforcement.
//!
//! Offline: no URL is ever fetched. Honors `FROB_LINT_ROOT` when set so `NAB-16`
//! (`scripts/e2e/sources.sh`) can exercise planted defects on a scratch tree.

mod public_engines {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};

    use frob_core::registry::sources::{
        FigureHow, LoadOptions, ReadingMark, RereadEntry, RereadResult, SourceKind, SourceRecord,
        SourceRegister, load, parse_str, reread_digest,
    };

    const TOPIC_MUJOCO: &str = "MuJoCo, MJX, MuJoCo Warp, Playground, mjlab";
    const TOPIC_NEWTON: &str = "Newton, Warp, Isaac Lab, Isaac Sim";
    const TOPIC_GENESIS: &str = "Genesis, ManiSkill, Drake";
    const TOPIC_GPU: &str = "GPU toolchains, arithmetic and hardware";

    const TOPICS: [&str; 4] = [TOPIC_MUJOCO, TOPIC_NEWTON, TOPIC_GENESIS, TOPIC_GPU];

    /// Frozen verbatim URL list from `NAB-12` (49 URLs: 14, 13, 6, 16 per topic).
    const FROZEN_URLS: &[(&str, &str)] = &[
        // Topic 1: MuJoCo, MJX, MuJoCo Warp, Playground, mjlab (14)
        (
            TOPIC_MUJOCO,
            "https://mujoco.readthedocs.io/en/latest/changelog.html",
        ),
        (
            TOPIC_MUJOCO,
            "https://mujoco.readthedocs.io/en/latest/mjx.html",
        ),
        (
            TOPIC_MUJOCO,
            "https://raw.githubusercontent.com/google-deepmind/mujoco/main/doc/mjx.rst",
        ),
        (
            TOPIC_MUJOCO,
            "https://github.com/google-deepmind/mujoco_warp",
        ),
        (
            TOPIC_MUJOCO,
            "https://mujoco.readthedocs.io/en/latest/mjwarp/index.html",
        ),
        (
            TOPIC_MUJOCO,
            "https://mujoco.readthedocs.io/en/latest/_sources/mjwarp/index.rst.txt",
        ),
        (
            TOPIC_MUJOCO,
            "https://mujoco.readthedocs.io/en/latest/mjwarp/",
        ),
        (
            TOPIC_MUJOCO,
            "https://github.com/google-deepmind/mujoco_warp/pull/1119",
        ),
        (
            TOPIC_MUJOCO,
            "https://github.com/google-deepmind/mujoco_warp/pull/1014",
        ),
        (
            TOPIC_MUJOCO,
            "https://github.com/google-deepmind/mujoco_warp/pull/989",
        ),
        (
            TOPIC_MUJOCO,
            "https://github.com/google-deepmind/mujoco_warp/issues/562",
        ),
        (TOPIC_MUJOCO, "https://arxiv.org/abs/2502.08844"),
        (TOPIC_MUJOCO, "https://arxiv.org/html/2502.08844"),
        (TOPIC_MUJOCO, "https://mujocolab.github.io/mjlab/nightly/"),
        // Topic 2: Newton, Warp, Isaac Lab, Isaac Sim (13)
        (TOPIC_NEWTON, "https://github.com/newton-physics/newton"),
        (
            TOPIC_NEWTON,
            "https://newton-physics.github.io/newton/stable/solvers/index.html",
        ),
        (
            TOPIC_NEWTON,
            "https://newton-physics.github.io/newton/latest/concepts/determinism.html",
        ),
        (
            TOPIC_NEWTON,
            "https://newton-physics.github.io/newton/latest/concepts/worlds.html",
        ),
        (
            TOPIC_NEWTON,
            "https://newton-physics.github.io/newton/1.2.0/api/newton_solvers.html",
        ),
        (
            TOPIC_NEWTON,
            "https://github.com/newton-physics/newton/pull/4312",
        ),
        (TOPIC_NEWTON, "https://arxiv.org/html/2603.16536v1"),
        (
            TOPIC_NEWTON,
            "https://nvidia.github.io/warp/latest/user_guide/execution_and_performance/deterministic_execution.html",
        ),
        (TOPIC_NEWTON, "https://arxiv.org/abs/2511.04831"),
        (
            TOPIC_NEWTON,
            "https://docs.nvidia.com/isaaclab/isaac-lab/reproducibility-and-determinism.md",
        ),
        (
            TOPIC_NEWTON,
            "https://docs.nvidia.com/isaaclab/isaac-lab/reproducibility-and-determinism",
        ),
        (
            TOPIC_NEWTON,
            "https://docs.nvidia.com/isaaclab/isaac-lab/spawning-multiple-assets.md",
        ),
        (
            TOPIC_NEWTON,
            "https://isaac-sim.github.io/IsaacLab/main/source/how-to/multi_asset_spawning.html",
        ),
        // Topic 3: Genesis, ManiSkill, Drake (6)
        (
            TOPIC_GENESIS,
            "https://github.com/Genesis-Embodied-AI/genesis-world",
        ),
        (
            TOPIC_GENESIS,
            "https://raw.githubusercontent.com/Genesis-Embodied-AI/Genesis/main/README.md",
        ),
        (
            TOPIC_GENESIS,
            "https://stoneztao.substack.com/p/the-new-hyped-genesis-simulator-is",
        ),
        (TOPIC_GENESIS, "https://arxiv.org/html/2410.00425v2"),
        (
            TOPIC_GENESIS,
            "https://drake.mit.edu/release_notes/release_notes.html",
        ),
        (TOPIC_GENESIS, "https://arxiv.org/abs/2110.10107"),
        // Topic 4: GPU toolchains, arithmetic and hardware (16)
        (TOPIC_GPU, "https://docs.rs/crate/cudarc/latest"),
        (
            TOPIC_GPU,
            "https://developer.nvidia.com/blog/introducing-cuda-rust-two-tracks-for-writing-gpu-kernels/",
        ),
        (
            TOPIC_GPU,
            "https://developer.apple.com/videos/play/wwdc2025/205/",
        ),
        (
            TOPIC_GPU,
            "https://developer.apple.com/forums/thread/844598",
        ),
        (
            TOPIC_GPU,
            "https://developer.apple.com/documentation/metal/mtlstoragemode/shared.md",
        ),
        (TOPIC_GPU, "https://docs.rs/objc2-metal"),
        (
            TOPIC_GPU,
            "https://www.apple.com/newsroom/2025/10/apple-unleashes-m5-the-next-big-leap-in-ai-performance-for-apple-silicon/",
        ),
        (TOPIC_GPU, "https://github.com/gfx-rs/wgpu/releases"),
        (TOPIC_GPU, "https://github.com/shader-slang/slang"),
        (
            TOPIC_GPU,
            "https://eprints.maths.manchester.ac.uk/2629/1/cahi18.pdf",
        ),
        (
            TOPIC_GPU,
            "https://pmc.ncbi.nlm.nih.gov/articles/PMC7735315/",
        ),
        (
            TOPIC_GPU,
            "https://www.roboticsproceedings.org/rss14/p38.pdf",
        ),
        (
            TOPIC_GPU,
            "https://people.csail.mit.edu/devadas/pubs/iros2019.pdf",
        ),
        (TOPIC_GPU, "https://arxiv.org/pdf/2109.06976"),
        (TOPIC_GPU, "https://arxiv.org/pdf/1709.03799"),
        (TOPIC_GPU, "https://arxiv.org/pdf/2006.03785"),
    ];

    #[derive(Debug, Clone)]
    struct FrozenMarkRow {
        source_id: String,
        topic: String,
        reading_index: usize,
        bracket_id: String,
        bracket_mark: ReadingMark,
        reading_mark: ReadingMark,
        locator: String,
    }

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root")
            .to_path_buf()
    }

    fn sources_root() -> PathBuf {
        std::env::var_os("FROB_LINT_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(repo_root)
    }

    fn load_live_register() -> SourceRegister {
        let path = sources_root().join("registries/sources.toml");
        load(&path).expect("registries/sources.toml must load cleanly")
    }

    fn load_frozen_marks() -> Vec<FrozenMarkRow> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/sources/public_engines_marks.tsv");
        let text = fs::read_to_string(&path).expect("public_engines_marks.tsv must be readable");
        let mut rows = Vec::new();
        for (line_no, raw_line) in text.lines().enumerate() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                7,
                "{}:{}: expected 7 tab-separated columns, got {}",
                path.display(),
                line_no + 1,
                cols.len()
            );
            let reading_index = cols[2]
                .parse::<usize>()
                .expect("reading_index column must be an integer");
            let bracket_mark =
                ReadingMark::parse(cols[4]).expect("bracket_mark column must be a valid mark");
            let reading_mark =
                ReadingMark::parse(cols[5]).expect("reading_mark column must be a valid mark");
            rows.push(FrozenMarkRow {
                source_id: cols[0].to_owned(),
                topic: cols[1].to_owned(),
                reading_index,
                bracket_id: cols[3].to_owned(),
                bracket_mark,
                reading_mark,
                locator: cols[6].to_owned(),
            });
        }
        rows
    }

    fn topic_sources(reg: &SourceRegister) -> Vec<&SourceRecord> {
        reg.sources
            .iter()
            .filter(|s| TOPICS.contains(&s.topic.as_str()))
            .collect()
    }

    fn is_src_pub_nnn(id: &str) -> bool {
        let Some(num) = id.strip_prefix("SRC-PUB-") else {
            return false;
        };
        num.len() == 3 && num.bytes().all(|b| b.is_ascii_digit())
    }

    fn check_marks_match_frozen_list(
        reg: &SourceRegister,
        frozen: &[FrozenMarkRow],
    ) -> Result<(), String> {
        for row in frozen {
            let Some(src) = reg.get(&row.source_id) else {
                return Err(format!("missing frozen source `{}`", row.source_id));
            };
            if src.topic != row.topic {
                return Err(format!(
                    "source `{}` topic mismatch: expected `{}`, got `{}`",
                    row.source_id, row.topic, src.topic
                ));
            }
            if !row.locator.is_empty() && src.locator != row.locator {
                return Err(format!(
                    "source `{}` locator mismatch: frozen `{}`, found `{}`",
                    row.source_id, row.locator, src.locator
                ));
            }
            let Some(reading) = src.readings.get(row.reading_index) else {
                return Err(format!(
                    "source `{}` missing reading[{}]",
                    row.source_id, row.reading_index
                ));
            };
            if reading.mark == row.reading_mark {
                continue;
            }
            let actual_rank = reading.mark.effective().weakness_rank();
            let frozen_rank = row.reading_mark.effective().weakness_rank();
            if actual_rank < frozen_rank {
                let has_confirmed_reread = src
                    .rereads
                    .iter()
                    .any(|rr| rr.result == RereadResult::Confirmed);
                if !has_confirmed_reread {
                    return Err(format!(
                        "source `{}` reading[{}] raised mark from {} to {} without a confirmed reread entry",
                        row.source_id,
                        row.reading_index,
                        row.reading_mark.as_str(),
                        reading.mark.as_str()
                    ));
                }
            } else {
                return Err(format!(
                    "source `{}` reading[{}] mark drift: frozen {}, found {}",
                    row.source_id,
                    row.reading_index,
                    row.reading_mark.as_str(),
                    reading.mark.as_str()
                ));
            }
        }
        Ok(())
    }

    fn check_no_url_is_fabricated(reg: &SourceRegister) -> Result<(), String> {
        let allowed: BTreeSet<&str> = FROZEN_URLS.iter().map(|(_, u)| *u).collect();
        for src in topic_sources(reg) {
            if src.locator.is_empty() {
                continue;
            }
            if !allowed.contains(src.locator.as_str()) {
                return Err(format!(
                    "source `{}` has fabricated or unrecognized URL `{}`",
                    src.id, src.locator
                ));
            }
        }
        Ok(())
    }

    fn check_by_eye_figures(reg: &SourceRegister) -> Result<(), String> {
        for src in topic_sources(reg) {
            for (ridx, r) in src.readings.iter().enumerate() {
                for fig in &r.figures {
                    if fig.how == FigureHow::FigureByEye && fig.uncertainty.trim().is_empty() {
                        return Err(format!(
                            "source `{}` reading[{ridx}] figure `{}` is figure-by-eye without uncertainty",
                            src.id, fig.name
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn is_iso_date_token(tok: &str) -> bool {
        let b = tok.as_bytes();
        b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && b[0..4].iter().all(u8::is_ascii_digit)
            && b[5..7].iter().all(u8::is_ascii_digit)
            && b[8..10].iter().all(u8::is_ascii_digit)
    }

    /// True iff `value` carries a numeric measurement (ignoring ISO dates and
    /// qualitative table/figure references like `Table A.5`).
    fn value_contains_numeric_quantity(value: &str) -> bool {
        let trimmed = value.trim();
        if trimmed.starts_with("Table ") || trimmed.starts_with("Fig.") {
            return false;
        }
        for raw_tok in trimmed.split_whitespace() {
            let tok =
                raw_tok.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '(' | ')' | '.'));
            if tok.is_empty() || is_iso_date_token(tok) {
                continue;
            }
            let bytes = tok.as_bytes();
            let starts_numeric = bytes[0].is_ascii_digit()
                || (matches!(bytes[0], b'+' | b'-')
                    && bytes.get(1).is_some_and(u8::is_ascii_digit));
            if starts_numeric {
                return true;
            }
        }
        false
    }

    fn check_figures_have_units(reg: &SourceRegister) -> Result<(), String> {
        for src in topic_sources(reg) {
            for (ridx, r) in src.readings.iter().enumerate() {
                for fig in &r.figures {
                    if fig.hardware.trim().is_empty() {
                        return Err(format!(
                            "source `{}` reading[{ridx}] figure `{}` has empty hardware (use `n/a` when table prints `—`)",
                            src.id, fig.name
                        ));
                    }
                    if value_contains_numeric_quantity(&fig.value) && fig.unit.trim().is_empty() {
                        return Err(format!(
                            "source `{}` reading[{ridx}] numeric figure `{}` (`{}`) has empty unit",
                            src.id, fig.name, fig.value
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn forty_nine_urls() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);
        assert_eq!(srcs.len(), 61, "four NAB-12 topics must hold 61 records");

        let mut actual_urls: BTreeSet<String> = BTreeSet::new();
        let mut urls_by_topic: BTreeMap<&str, usize> = BTreeMap::new();
        for s in &srcs {
            assert_eq!(s.kind, SourceKind::Public, "{} must have kind=public", s.id);
            assert!(
                is_src_pub_nnn(&s.id),
                "{} must match SRC-PUB-nnn format",
                s.id
            );
            assert_eq!(s.licence, "n/a", "{} must have licence=\"n/a\"", s.id);
            assert_eq!(
                s.read_on, "2026-11-21",
                "{} must have read_on=2026-11-21",
                s.id
            );
            if !s.locator.is_empty() {
                assert!(
                    !s.unlocated,
                    "{} has non-empty locator so unlocated must be false",
                    s.id
                );
                assert!(
                    actual_urls.insert(s.locator.clone()),
                    "duplicate URL locator `{}` on {}",
                    s.locator,
                    s.id
                );
                *urls_by_topic.entry(s.topic.as_str()).or_insert(0) += 1;
            }
        }

        let frozen_set: BTreeSet<String> =
            FROZEN_URLS.iter().map(|(_, u)| (*u).to_owned()).collect();
        assert_eq!(frozen_set.len(), 49);
        assert_eq!(actual_urls.len(), 49);
        assert_eq!(actual_urls, frozen_set);

        assert_eq!(urls_by_topic.get(TOPIC_MUJOCO).copied(), Some(14));
        assert_eq!(urls_by_topic.get(TOPIC_NEWTON).copied(), Some(13));
        assert_eq!(urls_by_topic.get(TOPIC_GENESIS).copied(), Some(6));
        assert_eq!(urls_by_topic.get(TOPIC_GPU).copied(), Some(16));
    }

    #[test]
    fn mark_counts() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);

        let mut readings_by_topic: BTreeMap<&str, usize> = BTreeMap::new();
        let mut reading_marks: BTreeMap<&str, usize> = BTreeMap::new();
        let mut total_readings = 0usize;

        for s in &srcs {
            for r in &s.readings {
                total_readings += 1;
                *readings_by_topic.entry(s.topic.as_str()).or_insert(0) += 1;
                *reading_marks.entry(r.mark.as_str()).or_insert(0) += 1;
                if r.mark == ReadingMark::P {
                    assert!(
                        r.may_cite_without_reading && !r.reread_before_gate,
                        "P reading on {} must be citable without reread",
                        s.id
                    );
                } else {
                    assert!(
                        !r.may_cite_without_reading && r.reread_before_gate,
                        "non-P reading ({}) on {} must require reread_before_gate",
                        r.mark.as_str(),
                        s.id
                    );
                }
            }
        }

        assert_eq!(total_readings, 64);
        assert_eq!(readings_by_topic.get(TOPIC_MUJOCO).copied(), Some(18));
        assert_eq!(readings_by_topic.get(TOPIC_NEWTON).copied(), Some(20));
        assert_eq!(readings_by_topic.get(TOPIC_GENESIS).copied(), Some(9));
        assert_eq!(readings_by_topic.get(TOPIC_GPU).copied(), Some(17));

        assert_eq!(reading_marks.get("P").copied().unwrap_or(0), 25);
        assert_eq!(reading_marks.get("F").copied().unwrap_or(0), 29);
        assert_eq!(reading_marks.get("S").copied().unwrap_or(0), 10);
        assert_eq!(reading_marks.get("R").copied().unwrap_or(0), 0);
        assert_eq!(reading_marks.get("M").copied().unwrap_or(0), 0);
        assert_eq!(reading_marks.get("U").copied().unwrap_or(0), 0);

        // Frozen plan-time bracket list: 61 brackets (18, 18, 8, 17) with 24 P, 29 F, 8 S.
        let frozen = load_frozen_marks();
        assert_eq!(
            frozen.len(),
            64,
            "frozen TSV must list all 64 split readings"
        );
        let mut seen_brackets: BTreeMap<String, (&str, ReadingMark)> = BTreeMap::new();
        for row in &frozen {
            if let Some((prev_topic, prev_mark)) = seen_brackets.get(&row.bracket_id) {
                assert_eq!(*prev_topic, row.topic.as_str());
                assert_eq!(*prev_mark, row.bracket_mark);
            } else {
                let topic_static = TOPICS
                    .iter()
                    .copied()
                    .find(|&t| t == row.topic)
                    .expect("known NAB-12 topic");
                seen_brackets.insert(row.bracket_id.clone(), (topic_static, row.bracket_mark));
            }
        }
        assert_eq!(seen_brackets.len(), 61);
        let mut brackets_by_topic: BTreeMap<&str, usize> = BTreeMap::new();
        let mut bracket_marks: BTreeMap<&str, usize> = BTreeMap::new();
        for (topic, mark) in seen_brackets.values() {
            *brackets_by_topic.entry(topic).or_insert(0) += 1;
            *bracket_marks.entry(mark.as_str()).or_insert(0) += 1;
        }
        assert_eq!(brackets_by_topic.get(TOPIC_MUJOCO).copied(), Some(18));
        assert_eq!(brackets_by_topic.get(TOPIC_NEWTON).copied(), Some(18));
        assert_eq!(brackets_by_topic.get(TOPIC_GENESIS).copied(), Some(8));
        assert_eq!(brackets_by_topic.get(TOPIC_GPU).copied(), Some(17));

        assert_eq!(bracket_marks.get("P").copied().unwrap_or(0), 24);
        assert_eq!(bracket_marks.get("F").copied().unwrap_or(0), 29);
        assert_eq!(bracket_marks.get("S").copied().unwrap_or(0), 8);
        assert_eq!(bracket_marks.get("R").copied().unwrap_or(0), 0);
        assert_eq!(bracket_marks.get("M").copied().unwrap_or(0), 0);
        assert_eq!(bracket_marks.get("U").copied().unwrap_or(0), 0);
    }

    #[test]
    fn split_marks_are_two_readings() {
        let reg = load_live_register();

        // 1. Genesis README: P at 1.4.7 for three README sentences; S elsewhere.
        let genesis = reg
            .sources
            .iter()
            .find(|s| {
                s.locator
                    == "https://raw.githubusercontent.com/Genesis-Embodied-AI/Genesis/main/README.md"
            })
            .expect("Genesis README record");
        assert_eq!(genesis.readings.len(), 2);
        assert_eq!(genesis.readings[0].mark, ReadingMark::P);
        assert_eq!(genesis.readings[0].version, "1.4.7");
        assert!(
            genesis.readings[0]
                .covers
                .contains("three README sentences")
        );
        assert!(genesis.readings[0].may_cite_without_reading);
        assert_eq!(genesis.readings[1].mark, ReadingMark::S);
        assert_eq!(genesis.readings[1].covers, "elsewhere");
        assert!(genesis.readings[1].reread_before_gate);

        // 2. Mixed-batch paper: P for abstract and Table A.5; S elsewhere.
        let mixed = reg
            .sources
            .iter()
            .find(|s| s.locator == "https://arxiv.org/html/2603.16536v1")
            .expect("mixed-batch paper record");
        assert_eq!(mixed.readings.len(), 2);
        assert_eq!(mixed.readings[0].mark, ReadingMark::P);
        assert!(mixed.readings[0].covers.contains("abstract"));
        assert!(mixed.readings[0].covers.contains("Table A.5"));
        assert!(mixed.readings[0].may_cite_without_reading);
        assert_eq!(mixed.readings[1].mark, ReadingMark::S);
        assert_eq!(mixed.readings[1].covers, "elsewhere");
        assert!(mixed.readings[1].reread_before_gate);

        // 3. Newton determinism page: P; also read at tag v1.8.0 with its per-solver table.
        let newton_det = reg
            .sources
            .iter()
            .find(|s| {
                s.locator
                    == "https://newton-physics.github.io/newton/latest/concepts/determinism.html"
            })
            .expect("Newton determinism page record");
        assert_eq!(newton_det.readings.len(), 2);
        assert_eq!(newton_det.readings[0].mark, ReadingMark::P);
        assert_eq!(newton_det.readings[1].mark, ReadingMark::P);
        assert_eq!(newton_det.readings[1].version, "1.8.0");
        assert!(newton_det.readings[1].covers.contains("per-solver table"));

        // Confirm these are the exact 3 multi-reading records across the 4 topics.
        let split_count = topic_sources(&reg)
            .into_iter()
            .filter(|s| s.readings.len() > 1)
            .count();
        assert_eq!(split_count, 3);
    }

    #[test]
    fn pinned_versions() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);

        let has_version = |title_substr: &str, ver: &str| {
            srcs.iter().any(|s| {
                s.title.contains(title_substr)
                    && (s.version == ver || s.readings.iter().any(|r| r.version == ver))
            })
        };

        assert!(has_version("MuJoCo changelog", "4.0.1"));
        assert!(has_version("MuJoCo XML reference", "4.0.1"));
        assert!(has_version("MuJoCo Warp", "4.0.1"));
        assert!(has_version("Newton", "1.8.0"));
        assert!(has_version("Newton", "1.2.0"));
        assert!(has_version("Warp 1.19.0", "1.19.0"));
        assert!(has_version("Isaac Lab 3.0.0", "3.0.0"));
        assert!(has_version("Isaac Sim 6.2.0", "6.2.0"));
        assert!(has_version("Genesis README", "1.4.7"));
        assert!(has_version("ManiSkill", "3.0.1"));
        assert!(has_version("Drake", "1.58.0"));
    }

    #[test]
    fn by_eye_figure_has_uncertainty() {
        let reg = load_live_register();
        check_by_eye_figures(&reg).expect("all live by-eye figures must carry uncertainty");

        let playground = reg
            .sources
            .iter()
            .find(|s| s.locator == "https://arxiv.org/abs/2502.08844")
            .expect("Playground paper record");
        let fig = playground.readings[0]
            .figures
            .iter()
            .find(|f| f.name == "Quadruped joystick training time")
            .expect("410 s quadruped joystick training time figure");
        assert_eq!(fig.how, FigureHow::FigureByEye);
        assert_eq!(fig.uncertainty, "± 20 s");
        assert_eq!(fig.hardware, "RTX 4090");
        assert!(fig.value.contains("410 s"));

        // Negative control: 410 s figure stored without its uncertainty must fail.
        let bad_toml = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-016"
kind = "public"
topic = "MuJoCo, MJX, MuJoCo Warp, Playground, mjlab"
title = "MuJoCo Playground (arXiv:2502.08844)"
locator = "https://arxiv.org/abs/2502.08844"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "Fig. 13 rendered and read by eye"
  figures = [
    { name = "Quadruped joystick training time", value = "about 410 s on one RTX 4090", unit = "s", hardware = "RTX 4090", how = "figure-by-eye" }
  ]
"#;
        let bad_reg = parse_str(bad_toml, "bad_by_eye.toml", &LoadOptions::default())
            .expect("TOML parses cleanly");
        let err = check_by_eye_figures(&bad_reg)
            .expect_err("by-eye figure without uncertainty must be refused");
        assert!(
            err.contains("figure-by-eye without uncertainty"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn benchmark_page_is_unlocated() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);

        let bench = srcs
            .iter()
            .find(|s| s.title == "MuJoCo Warp nightly benchmark")
            .expect("MuJoCo Warp nightly benchmark record");
        assert!(bench.unlocated);
        assert!(bench.locator.is_empty());

        let unlocated: Vec<&SourceRecord> = srcs.iter().copied().filter(|s| s.unlocated).collect();
        assert_eq!(
            unlocated.len(),
            12,
            "61 records minus 49 URLs must equal 12 unlocated records"
        );
        for u in &unlocated {
            assert!(
                u.locator.is_empty(),
                "unlocated record {} must have empty locator",
                u.id
            );
            assert!(
                !u.title.trim().is_empty(),
                "unlocated record {} must have an exact non-empty title",
                u.id
            );
        }
    }

    #[test]
    fn figure_values() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);

        let mut figures_by_name = BTreeMap::new();
        for s in &srcs {
            for r in &s.readings {
                for f in &r.figures {
                    assert!(
                        figures_by_name.insert(f.name.as_str(), (s, r, f)).is_none(),
                        "duplicate figure name `{}`",
                        f.name
                    );
                }
            }
        }
        assert_eq!(
            figures_by_name.len(),
            11,
            "NAB-12 table requires exactly 11 typed figures"
        );

        let (_, _, throughput) = figures_by_name
            .get("Humanoid (G1) physics throughput")
            .expect("throughput figure");
        assert_eq!(throughput.value, "2.55 M world-steps/s at 8,192 worlds");
        assert_eq!(throughput.hardware, "RTX 6000 Ada");
        assert_eq!(throughput.how, FigureHow::RawText);

        let (_, _, mem) = figures_by_name
            .get("Memory per humanoid world")
            .expect("memory figure");
        assert_eq!(mem.value, "88.4 kB per G1 world");
        assert_eq!(mem.hardware, "n/a");

        let (_, _, joy) = figures_by_name
            .get("Quadruped joystick training time")
            .expect("joystick training figure");
        assert!(joy.value.contains("410 s"));
        assert_eq!(joy.hardware, "RTX 4090");
        assert_eq!(joy.how, FigureHow::FigureByEye);
        assert_eq!(joy.uncertainty, "± 20 s");

        let (_, _, mjlab) = figures_by_name
            .get("mjlab nightly figures")
            .expect("mjlab figure");
        assert_eq!(mjlab.value, "at 4,096 environments");
        assert_eq!(mjlab.hardware, "RTX 5090");

        let (_, _, trace) = figures_by_name
            .get("Event trace of a humanoid step")
            .expect("event trace figure");
        assert!(
            trace
                .value
                .contains("262 ns per world-step at 8,192 worlds")
        );
        assert!(trace.value.contains("53 ns"));
        assert!(trace.value.contains("124 ns"));
        assert!(trace.value.contains("38 ns"));

        let (_, _, compile) = figures_by_name
            .get("Cold and cached kernel compile times")
            .expect("compile times figure");
        assert!(compile.value.contains("about 96 s cold"));
        assert!(compile.value.contains("under 1 s cached"));

        let (_, _, cpu) = figures_by_name
            .get("CPU rates of the classic humanoid")
            .expect("CPU rates figure");
        assert!(cpu.value.contains("650 k steps/s"));
        assert!(cpu.value.contains("1.8 M steps/s"));
        assert_eq!(cpu.hardware, "CPU");

        let (_, _, mixed) = figures_by_name
            .get("Mixed batch of three body plans")
            .expect("mixed batch figure");
        assert_eq!(mixed.value, "Table A.5");

        let (_, _, newton_pr) = figures_by_name
            .get("A Newton pull request")
            .expect("Newton PR figure");
        assert_eq!(newton_pr.value, "closed unmerged on 2026-11-02");

        let (_, _, bw) = figures_by_name
            .get("Memory bandwidth of this chip configuration")
            .expect("memory bandwidth figure");
        assert_eq!(bw.value, "as stated on the page");
        assert_eq!(bw.hardware, "Apple M5 family");

        let (_, _, metal) = figures_by_name
            .get("Metal single-precision arithmetic")
            .expect("Metal arithmetic figure");
        assert_eq!(metal.value, "no control of rounding or subnormal handling");

        // Arithmetic pins from NAB-12 Known Answers:
        // 1 / 262 ns = 3.82 M world-steps/s; 53/262 = 20%; 124/262 = 47%; 8,192 * 88.4 kB = 724 MB.
        let rate_m_per_s = 1.0_f64 / 262e-9_f64 / 1e6_f64;
        assert!(
            (rate_m_per_s - 3.82_f64).abs() < 0.01_f64,
            "1 / 262 ns = {rate_m_per_s:.4} M world-steps/s"
        );
        let recursion_pct = 53.0_f64 / 262.0_f64 * 100.0_f64;
        assert!(
            (recursion_pct.round() - 20.0_f64).abs() < f64::EPSILON,
            "53/262 = {recursion_pct:.2}%"
        );
        let solve_pct = 124.0_f64 / 262.0_f64 * 100.0_f64;
        assert!(
            (solve_pct.round() - 47.0_f64).abs() < f64::EPSILON,
            "124/262 = {solve_pct:.2}%"
        );
        let batch_mb = 8_192.0_f64 * 88.4_f64 / 1_000.0_f64;
        assert!(
            (batch_mb.round() - 724.0_f64).abs() < f64::EPSILON,
            "8,192 * 88.4 kB = {batch_mb:.2} MB"
        );
    }

    #[test]
    fn marks_match_frozen_list() {
        let reg = load_live_register();
        let frozen = load_frozen_marks();
        check_marks_match_frozen_list(&reg, &frozen)
            .expect("live sources.toml marks must match frozen plan-time list");

        let frozen_005: Vec<FrozenMarkRow> = frozen
            .iter()
            .filter(|r| r.source_id == "SRC-PUB-005")
            .cloned()
            .collect();
        assert_eq!(frozen_005.len(), 1);

        // Negative control 1 (NAB-16 plant `mark-raised`): raising F -> P without a confirmed
        // reread entry MUST fail.
        let raised_no_reread = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-005"
kind = "public"
topic = "MuJoCo, MJX, MuJoCo Warp, Playground, mjlab"
title = "MuJoCo MJX documentation source (mjx.rst)"
locator = "https://raw.githubusercontent.com/google-deepmind/mujoco/main/doc/mjx.rst"
read_on = "2026-11-21"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "MJX documentation reStructuredText source"

[history]
reread_digests = []
"#;
        let reg_bad = parse_str(
            raised_no_reread,
            "mark_raised.toml",
            &LoadOptions::default(),
        )
        .expect("planted TOML parses");
        let err = check_marks_match_frozen_list(&reg_bad, &frozen_005)
            .expect_err("raising F -> P without confirmed reread must be refused");
        assert!(
            err.contains("SRC-PUB-005") && err.contains("without a confirmed reread"),
            "unexpected error: {err}"
        );

        // Negative control 2: raising F -> P with a non-confirmed (`corrected`) reread still fails.
        let rr_corr = RereadEntry {
            date: "2026-12-01".to_owned(),
            session: "session:n00-34".to_owned(),
            at_version: "4.0.1".to_owned(),
            result: RereadResult::Corrected,
            note: "mismatch found on re-read".to_owned(),
            record: "ledger:reread-005-corr".to_owned(),
        };
        let digest_corr = reread_digest("SRC-PUB-005", &rr_corr);
        let raised_corrected = format!(
            r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-005"
kind = "public"
topic = "MuJoCo, MJX, MuJoCo Warp, Playground, mjlab"
title = "MuJoCo MJX documentation source (mjx.rst)"
locator = "https://raw.githubusercontent.com/google-deepmind/mujoco/main/doc/mjx.rst"
read_on = "2026-11-21"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "MJX documentation reStructuredText source"

  [[source.reread]]
  date = "2026-12-01"
  session = "session:n00-34"
  at_version = "4.0.1"
  result = "corrected"
  note = "mismatch found on re-read"
  record = "ledger:reread-005-corr"

[history]
reread_digests = ["{digest_corr}"]
"#
        );
        let reg_corr = parse_str(
            &raised_corrected,
            "mark_corrected.toml",
            &LoadOptions::default(),
        )
        .expect("corrected reread TOML parses");
        check_marks_match_frozen_list(&reg_corr, &frozen_005)
            .expect_err("raising F -> P with result=corrected must still be refused");

        // Positive control: raising F -> P WITH an append-only confirmed reread + matching
        // `[history].reread_digests` entry is accepted.
        let rr_ok = RereadEntry {
            result: RereadResult::Confirmed,
            note: "primary re-read of mjx.rst".to_owned(),
            record: "ledger:reread-005".to_owned(),
            ..rr_corr
        };
        let digest_ok = reread_digest("SRC-PUB-005", &rr_ok);
        let raised_confirmed = raised_corrected
            .replace("result = \"corrected\"", "result = \"confirmed\"")
            .replace("mismatch found on re-read", "primary re-read of mjx.rst")
            .replace("ledger:reread-005-corr", "ledger:reread-005")
            .replace(&digest_corr, &digest_ok);
        let reg_ok = parse_str(
            &raised_confirmed,
            "mark_confirmed.toml",
            &LoadOptions::default(),
        )
        .expect("confirmed reread TOML parses");
        check_marks_match_frozen_list(&reg_ok, &frozen_005)
            .expect("raising F -> P with confirmed reread must be accepted");
    }

    #[test]
    fn no_url_is_fabricated() {
        let reg = load_live_register();
        check_no_url_is_fabricated(&reg).expect("every live URL must appear verbatim in NAB-12");

        // Negative control (NAB-16 plant `fabricated-url`): inventing a URL for the unlocated
        // MuJoCo Warp nightly benchmark page must fail.
        let planted = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-015"
kind = "public"
topic = "MuJoCo, MJX, MuJoCo Warp, Playground, mjlab"
title = "MuJoCo Warp nightly benchmark"
locator = "https://mujoco.readthedocs.io/en/latest/mjwarp/nightly-benchmark.html"
unlocated = false
read_on = "2026-11-21"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "2.55 M G1 world-steps/s at 8,192 worlds"

[history]
reread_digests = []
"#;
        let reg_bad = parse_str(planted, "fabricated_url.toml", &LoadOptions::default())
            .expect("planted TOML parses");
        let err = check_no_url_is_fabricated(&reg_bad)
            .expect_err("fabricated URL for benchmark page must be refused");
        assert!(
            err.contains("SRC-PUB-015") && err.contains("fabricated"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn figures_have_units() {
        let reg = load_live_register();
        check_figures_have_units(&reg).expect(
            "every live figure must have non-empty hardware and numeric figures must have units",
        );

        // Negative control 1: numeric figure with no unit must be refused.
        let missing_unit = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-015"
kind = "public"
topic = "MuJoCo, MJX, MuJoCo Warp, Playground, mjlab"
title = "MuJoCo Warp nightly benchmark"
locator = ""
unlocated = true
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "88.4 per G1 world"
  figures = [
    { name = "Memory per humanoid world", value = "88.4", hardware = "n/a", how = "raw-text" }
  ]
"#;
        let reg_no_unit = parse_str(missing_unit, "no_unit.toml", &LoadOptions::default())
            .expect("fixture parses");
        let err = check_figures_have_units(&reg_no_unit)
            .expect_err("numeric figure without unit must be refused");
        assert!(err.contains("empty unit"), "unexpected error: {err}");

        // Negative control 2: figure with empty hardware must be refused.
        let missing_hw = missing_unit.replace(
            "value = \"88.4\", hardware = \"n/a\"",
            "value = \"88.4 kB\", unit = \"kB/world\", hardware = \"\"",
        );
        let reg_no_hw =
            parse_str(&missing_hw, "no_hw.toml", &LoadOptions::default()).expect("fixture parses");
        let err_hw = check_figures_have_units(&reg_no_hw)
            .expect_err("figure without hardware must be refused");
        assert!(
            err_hw.contains("empty hardware"),
            "unexpected error: {err_hw}"
        );
    }
}
