#![deny(unsafe_code)]

//! Content and integrity tests for `registries/sources.toml` (`frob.sources/1`).
//!
//! - Module `public_engines` verifies `NAB-12` (Appendix H.3, first four topics):
//!   49 URLs, 12 unlocated documents (61 brackets -> 64 readings after the split rule),
//!   exact plan-time mark counts, pinned incumbent versions, all 11 typed figures with
//!   arithmetic pins, frozen plan-time marks comparison, fabricated-URL refusal, and
//!   unit/hardware/uncertainty enforcement.
//! - Module `plan_checks` verifies `NAB-15` (Appendix H.5):
//!   all 25 `plan-check` records (`SRC-CHK-01`..`SRC-CHK-25`), the reproduction archive
//!   record (`SRC-REC-05`) with its four git revisions and live SHA-256 verification,
//!   every exact arithmetic identity and negative control of step 3, the three recorded
//!   limits, and fail-closed `PlanCheckStatus` gating.
//! - Module `references_and_unverified` verifies `NAB-14` (Appendix H.4 and H.6):
//!   all 43 standard references (`SRC-REF-01`..`SRC-REF-43`) in five groups (18, 14, 4,
//!   6, 1) with mark `M`, Smale's α-theory constant `(13 − 3√17)/4 ≈ 0.157671`, the
//!   context-only collaborative-robot specification and conformity-wording guard, all
//!   13 `[[unverified]]` items (`NV-01`..`NV-13`), live settler resolution against
//!   `gates.toml`/`open.toml`/beads, `status`-change `record` enforcement, and zero
//!   `R`/`M` marks across the public source register.
//! - Module `local` verifies `NAB-11` (Appendix H.2):
//!   all 195 local records across 11 local topics, the 5 recorded sibling commits,
//!   all 9 recorded line ranges, the 3 `defect-report` paths forbidden from workspace
//!   manifests, the `fs-conform` non-conformal note, `SRC-MACH-01` (6 machine figures),
//!   `SRC-REC-01`..`SRC-REC-05` planning records and audit arithmetic, sibling path
//!   existence at pinned stack-lock commits, and empty-`repo` confinement to `~/` files.
//! - Module `public_research` verifies `NAB-13` (Appendix H.3, topics 5–13):
//!   all 106 public research records (`SRC-PUB-062`..`SRC-PUB-167`: 98 verbatim URLs,
//!   4 derived arXiv records, 1 derived scheme-less dial-mpc record, 3 unlocated records),
//!   exact per-topic URL/reading counts, 102 brackets -> 110 readings (18 P, 66 F, 24 S,
//!   2 U) and combined public totals (147 URLs, 163 brackets, 174 readings, 0 R/M),
//!   shared-bracket copies, the two uncitable `U` sources, frozen marks & negative
//!   controls, versioned readings on `arXiv 2510.25850` (`#minutes-and-dollars` v2 only),
//!   all 7 typed figures including `1/(1 - 0.674) = 3.07` (`how = "derived"`), unverified
//!   asset-collection licences, and fabricated-URL refusal.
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

mod plan_checks {
    use std::fmt::Write as _;
    use std::fs;
    use std::path::{Path, PathBuf};

    use frob_core::registry::sources::{
        ArchiveRevision, FigureHow, LoadOptions, PlanCheckStatus, ReadingMark, SourceFigure,
        SourceKind, SourceRecord, SourceRegister, load, load_with_options,
    };

    const EXPECTED_TABLE_ORDER: [(&str, &str); 25] = [
        ("SRC-CHK-01", "Static stance family"),
        ("SRC-CHK-02", "Stance falsifier"),
        ("SRC-CHK-03", "Material probe"),
        ("SRC-CHK-04", "Pad family"),
        ("SRC-CHK-05", "Sensor aliasing"),
        ("SRC-CHK-06", "Docking, two gains"),
        ("SRC-CHK-07", "Docking, three gains"),
        ("SRC-CHK-08", "Specialized against composed solver"),
        ("SRC-CHK-09", "Timing ceiling of that test"),
        ("SRC-CHK-10", "Labels and deadlines"),
        ("SRC-CHK-11", "Decision reuse"),
        ("SRC-CHK-12", "Shared bus"),
        ("SRC-CHK-13", "Admission fixtures"),
        ("SRC-CHK-14", "Boundary screen on three GPUs"),
        ("SRC-CHK-15", "Static against dynamic sill"),
        ("SRC-CHK-16", "Sampled wheel loop"),
        ("SRC-CHK-17", "Winding feed-forward term"),
        ("SRC-CHK-18", "Fixed-n rule enumeration"),
        ("SRC-CHK-19", "Power of the draft decision rule"),
        ("SRC-CHK-20", "Half-precision conditioning"),
        ("SRC-CHK-21", "Humanoid conditioning"),
        ("SRC-CHK-22", "CPU incumbent rate on this Mac"),
        ("SRC-CHK-23", "Metal device query"),
        ("SRC-CHK-24", "Worked numbers of the body chapters"),
        ("SRC-CHK-25", "Worked artifacts of the specification"),
    ];

    const UNRETAINED_SCRIPT_IDS: [&str; 4] =
        ["SRC-CHK-20", "SRC-CHK-21", "SRC-CHK-22", "SRC-CHK-23"];

    const EXPECTED_LIMITS: [&str; 3] = [
        "None used FrankenSim dynamics, FrankenSim contact or a real sensor pipeline. The analytic pilots used small CPU programs and conventional solvers; the native runs executed one scalar decision kernel; the planar sill pilots used their own law and scorer. No hypothesis of the program was tested by running FrankenRobotics code, because none existed.",
        "Every pilot's strong baseline tied or won. A lifted linear program tied the projection; a programmed expert tied the probe generator and direct measurement beat both on the withheld law; exact Bayes tied the sensor calculation; a scenario tree tied the docking family; a dependency graph tied the receipt; quantifier elimination produced the pusher answers (8 of 12 queries directly). What survives is an interface and a discipline, not a speed claim.",
        "No physical claim follows. The material laws are artificial, the loads stipulated, the plants scalar or planar.",
    ];

    const RERUN_OWNER_BEADS: [&str; 6] =
        ["BD-030", "BD-041", "BD-042", "BD-043", "N38a-11", "N00-35"];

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

    fn plan_check_records(reg: &SourceRegister) -> Vec<&SourceRecord> {
        reg.sources
            .iter()
            .filter(|s| s.kind == SourceKind::PlanCheck)
            .collect()
    }

    fn figure_by_name<'a>(src: &'a SourceRecord, name: &str) -> &'a SourceFigure {
        src.readings
            .iter()
            .flat_map(|r| r.figures.iter())
            .find(|f| f.name == name)
            .expect("expected named figure on plan-check record")
    }

    fn parse_u64_fig(src: &SourceRecord, name: &str) -> u64 {
        figure_by_name(src, name)
            .value
            .parse::<u64>()
            .expect("figure value must be an integer")
    }

    fn parse_f64_fig(src: &SourceRecord, name: &str) -> f64 {
        figure_by_name(src, name)
            .value
            .parse::<f64>()
            .expect("figure value must be a decimal number")
    }

    fn parse_rational_fig(src: &SourceRecord, name: &str) -> (i64, i64) {
        let raw = &figure_by_name(src, name).value;
        let (num_s, den_s) = raw
            .split_once('/')
            .expect("rational figure must have `num/den` form");
        let num = num_s.trim().parse::<i64>().expect("valid numerator");
        let den = den_s.trim().parse::<i64>().expect("valid denominator");
        assert!(den > 0, "denominator must be positive");
        (num, den)
    }

    /// Pure-Rust FIPS 180-4 SHA-256 returning lowercase 64-char hex digest.
    fn sha256_hex(data: &[u8]) -> String {
        const K: [u32; 64] = [
            0x428a_2f98,
            0x7137_4491,
            0xb5c0_fbcf,
            0xe9b5_dba5,
            0x3956_c25b,
            0x59f1_11f1,
            0x923f_82a4,
            0xab1c_5ed5,
            0xd807_aa98,
            0x1283_5b01,
            0x2431_85be,
            0x550c_7dc3,
            0x72be_5d74,
            0x80de_b1fe,
            0x9bdc_06a7,
            0xc19b_f174,
            0xe49b_69c1,
            0xefbe_4786,
            0x0fc1_9dc6,
            0x240c_a1cc,
            0x2de9_2c6f,
            0x4a74_84aa,
            0x5cb0_a9dc,
            0x76f9_88da,
            0x983e_5152,
            0xa831_c66d,
            0xb003_27c8,
            0xbf59_7fc7,
            0xc6e0_0bf3,
            0xd5a7_9147,
            0x06ca_6351,
            0x1429_2967,
            0x27b7_0a85,
            0x2e1b_2138,
            0x4d2c_6dfc,
            0x5338_0d13,
            0x650a_7354,
            0x766a_0abb,
            0x81c2_c92e,
            0x9272_2c85,
            0xa2bf_e8a1,
            0xa81a_664b,
            0xc24b_8b70,
            0xc76c_51a3,
            0xd192_e819,
            0xd699_0624,
            0xf40e_3585,
            0x106a_a070,
            0x19a4_c116,
            0x1e37_6c08,
            0x2748_774c,
            0x34b0_bcb5,
            0x391c_0cb3,
            0x4ed8_aa4a,
            0x5b9c_ca4f,
            0x682e_6ff3,
            0x748f_82ee,
            0x78a5_636f,
            0x84c8_7814,
            0x8cc7_0208,
            0x90be_fffa,
            0xa450_6ceb,
            0xbef9_a3f7,
            0xc671_78f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09_e667,
            0xbb67_ae85,
            0x3c6e_f372,
            0xa54f_f53a,
            0x510e_527f,
            0x9b05_688c,
            0x1f83_d9ab,
            0x5be0_cd19,
        ];

        let bit_len = u64::try_from(data.len())
            .expect("archive length fits u64")
            .wrapping_mul(8);
        let mut msg = Vec::with_capacity(data.len() + 72);
        msg.extend_from_slice(data);
        msg.push(0x80);
        while (msg.len() % 64) != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bit_len.to_be_bytes());

        let (chunks, remainder) = msg.as_chunks::<64>();
        assert!(remainder.is_empty());
        for chunk in chunks {
            let mut w = [0u32; 64];
            let (words, word_rem) = chunk.as_chunks::<4>();
            assert!(word_rem.is_empty());
            for (slot, word_bytes) in w.iter_mut().take(16).zip(words) {
                *slot = u32::from_be_bytes(*word_bytes);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }

            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
            for (&k, &wi) in K.iter().zip(w.iter()) {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(k)
                    .wrapping_add(wi);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);

                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }

            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }

        let mut out = String::with_capacity(64);
        for word in h {
            let _ = write!(out, "{word:08x}");
        }
        out
    }

    fn match_archive_revision<'a>(
        revisions: &'a [ArchiveRevision],
        observed_sha256: &str,
        observed_bytes: u64,
    ) -> Result<&'a ArchiveRevision, String> {
        let matches: Vec<&ArchiveRevision> = revisions
            .iter()
            .filter(|rev| rev.sha256 == observed_sha256 && rev.bytes == observed_bytes)
            .collect();
        if matches.len() == 1 {
            Ok(matches[0])
        } else {
            Err(format!(
                "src.archive-unknown-revision: observed bytes={observed_bytes} sha256={observed_sha256} matched {} recorded revision(s)",
                matches.len()
            ))
        }
    }

    fn compare_exact_count(recorded: u64, observed: u64) -> PlanCheckStatus {
        if recorded == observed {
            PlanCheckStatus::Reproduced
        } else {
            PlanCheckStatus::Differs
        }
    }

    fn validate_pusher_ceiling(
        composed_full_us: f64,
        specialized_full_us: f64,
        specialized_solve_us: f64,
        claimed_ceiling: f64,
    ) -> Result<f64, String> {
        let residual = specialized_full_us - specialized_solve_us;
        let exact_ceiling = composed_full_us / residual;
        if (claimed_ceiling - exact_ceiling).abs() > 0.005 {
            return Err(format!(
                "invalid pusher ceiling {claimed_ceiling:.4}: expected 842.8 ÷ 575.7 = {exact_ceiling:.4} (withdrawn ratio-of-ratios derivations such as 1.345 ÷ 0.94 are refused)"
            ));
        }
        Ok(exact_ceiling)
    }

    #[test]
    fn twenty_five_checks() {
        let reg = load_live_register();
        let checks = plan_check_records(&reg);
        assert_eq!(
            checks.len(),
            25,
            "registries/sources.toml must contain exactly 25 plan-check records"
        );
        assert!(
            reg.get("SRC-CHK-26").is_none(),
            "NAB-15 step 2a forbids allocating SRC-CHK-26 for the unrecorded held-command device pilot"
        );

        for chk in &checks {
            assert!(
                !chk.cited_in.is_empty(),
                "{} must carry non-empty cited_in",
                chk.id
            );
            assert_eq!(
                chk.readings.len(),
                1,
                "{} must carry one plan-time reading",
                chk.id
            );
            let r = &chk.readings[0];
            assert_eq!(r.mark, ReadingMark::P, "{} reading mark must be P", chk.id);
            assert!(
                !r.figures.is_empty(),
                "{} must carry typed executed figures",
                chk.id
            );
            for fig in &r.figures {
                assert_eq!(
                    fig.how,
                    FigureHow::Executed,
                    "{} figure `{}` must have how = executed",
                    chk.id,
                    fig.name
                );
                assert!(
                    !fig.hardware.trim().is_empty(),
                    "{} figure `{}` must have non-empty hardware",
                    chk.id,
                    fig.name
                );
            }

            // No plan-check source record may embed a re-run owner bead key (N38a-10 owns those).
            for owner in RERUN_OWNER_BEADS {
                assert!(
                    !chk.title.contains(owner)
                        && !r.covers.contains(owner)
                        && !chk.cited_in.iter().any(|c| c.contains(owner)),
                    "{} must not name re-run owner `{owner}`",
                    chk.id
                );
            }

            let is_unretained = UNRETAINED_SCRIPT_IDS.contains(&chk.id.as_str());
            if is_unretained {
                assert!(
                    !chk.scripts_retained,
                    "{} must have scripts_retained = false",
                    chk.id
                );
                assert!(
                    chk.unlocated && chk.locator.is_empty(),
                    "{} without retained script must be unlocated with empty locator",
                    chk.id
                );
            } else {
                assert!(
                    chk.scripts_retained,
                    "{} must have scripts_retained = true",
                    chk.id
                );
                assert!(
                    chk.locator.starts_with("SRC-REC-05:"),
                    "{} must point into SRC-REC-05:<inner path>, got `{}`",
                    chk.id,
                    chk.locator
                );
            }
        }
    }

    #[test]
    fn ids_pc01_to_pc25_in_table_order() {
        let reg = load_live_register();
        let checks = plan_check_records(&reg);
        let actual: Vec<(&str, &str)> = checks
            .iter()
            .map(|c| (c.id.as_str(), c.title.as_str()))
            .collect();
        assert_eq!(actual, EXPECTED_TABLE_ORDER);
    }

    #[test]
    fn archive_revisions() {
        // Self-check pure-Rust SHA-256 against NIST FIPS 180-4 test vector `"abc"`.
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let reg = load_live_register();
        let rec = reg
            .get("SRC-REC-05")
            .expect("SRC-REC-05 archive record must exist");
        assert_eq!(rec.kind, SourceKind::PlanningRecord);
        assert_eq!(rec.locator, "planning/astra-10x-reproduction.zip");
        assert_eq!(rec.revisions.len(), 4);
        assert_eq!(rec.cited_revision, "a635b91");

        let expected_revs: [(&str, u64, &str, u64); 4] = [
            (
                "7041f51",
                230_188,
                "291471cc53fa462bf3d786519f582213eb8cd06b9ace50fbf79603f9a01689c1",
                0,
            ),
            (
                "a635b91",
                241_568,
                "0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f",
                161,
            ),
            (
                "4d99e2a",
                258_254,
                "68cb587f8d02c695bc22a8538d5d2b9e6eed8f19471e0b282ddc417a6c64023d",
                0,
            ),
            (
                "47e8e89",
                275_178,
                "9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980",
                179,
            ),
        ];
        for (actual, (commit, bytes, sha, entries)) in rec.revisions.iter().zip(expected_revs) {
            assert_eq!(actual.commit, commit);
            assert_eq!(actual.bytes, bytes);
            assert_eq!(actual.sha256, sha);
            assert_eq!(actual.entries, entries);
        }

        // Cited digest equals the `a635b91` row.
        let cited = rec
            .revisions
            .iter()
            .find(|r| r.commit == rec.cited_revision)
            .expect("cited_revision must resolve to a recorded row");
        assert_eq!(
            cited.sha256,
            "0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f"
        );
        assert_eq!(cited.bytes, 241_568);
        assert_eq!(cited.entries, 161);

        // Locate the single `.zip` under `planning/` (honoring `FROB_LINT_ROOT` if present).
        let planning_dir = {
            let candidate = sources_root().join("planning");
            if candidate.is_dir() {
                candidate
            } else {
                repo_root().join("planning")
            }
        };
        let mut zips: Vec<PathBuf> = fs::read_dir(&planning_dir)
            .expect("read planning/ directory")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("zip"))
            .collect();
        zips.sort();
        assert_eq!(
            zips.len(),
            1,
            "expected exactly one .zip under planning/, found {:?}",
            zips
        );

        let bytes = fs::read(&zips[0]).expect("read planning archive zip");
        let digest = sha256_hex(&bytes);
        let matched = match_archive_revision(
            &rec.revisions,
            &digest,
            u64::try_from(bytes.len()).expect("archive byte length fits u64"),
        )
        .expect("working-tree planning/*.zip must match exactly one recorded revision");
        let matched_report = format!(
            "SRC-REC-05 working-tree archive matched revision {} (bytes={}, entries={}, sha256={})",
            matched.commit, matched.bytes, matched.entries, matched.sha256
        );
        assert!(matched_report.contains("47e8e89"), "{matched_report}");
        assert_eq!(matched.commit, "47e8e89");
        assert_eq!(matched.bytes, 275_178);
        assert_eq!(matched.entries, 179);

        // Negative control: unknown/tampered archive digest fails `src.archive-unknown-revision`.
        let unknown_digest = sha256_hex(b"tampered planning archive");
        let err = match_archive_revision(&rec.revisions, &unknown_digest, 24)
            .expect_err("unrecorded archive digest must fail src.archive-unknown-revision");
        assert!(
            err.contains("src.archive-unknown-revision"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn pc02_springs_sum_and_exceed_rating() {
        let reg = load_live_register();
        let pc02 = reg.get("SRC-CHK-02").expect("SRC-CHK-02");
        let loads = [
            parse_u64_fig(pc02, "spring_load_1"),
            parse_u64_fig(pc02, "spring_load_2"),
            parse_u64_fig(pc02, "spring_load_3"),
            parse_u64_fig(pc02, "spring_load_4"),
        ];
        let rating = parse_u64_fig(pc02, "foot_rating");
        assert_eq!(loads, [175, 115, 85, 25]);
        assert_eq!(loads.iter().sum::<u64>(), 400);
        assert_eq!(rating, 160);
        assert!(
            loads.iter().copied().max().unwrap_or(0) > rating,
            "max passive spring load (175 N) must exceed 160 N rating"
        );
    }

    #[test]
    fn pc03_probe_counts() {
        let reg = load_live_register();
        let pc03 = reg.get("SRC-CHK-03").expect("SRC-CHK-03");
        let in_class_ok = parse_u64_fig(pc03, "in_class_correct");
        let in_class_total = parse_u64_fig(pc03, "in_class_total");
        let withheld_ok = parse_u64_fig(pc03, "withheld_law_correct");
        let withheld_total = parse_u64_fig(pc03, "withheld_law_total");
        let direct_ok = parse_u64_fig(pc03, "direct_dwell_correct");
        let total = parse_u64_fig(pc03, "total_cases");

        assert_eq!(in_class_ok, 675);
        assert_eq!(in_class_total, 675);
        assert_eq!(withheld_ok, 0);
        assert_eq!(withheld_total, 225);
        assert_eq!(in_class_total + withheld_total, total);
        assert_eq!(total, 900);
        assert_eq!(direct_ok, 900);
    }

    #[test]
    fn pc05_alias_fractions_increase() {
        let reg = load_live_register();
        let pc05 = reg.get("SRC-CHK-05").expect("SRC-CHK-05");
        let r_shared = parse_rational_fig(pc05, "shared_error_bit_success");
        let r3 = parse_rational_fig(pc05, "bayes_success_3_reads");
        let r5 = parse_rational_fig(pc05, "bayes_success_5_reads");
        let r7 = parse_rational_fig(pc05, "bayes_success_7_reads");

        assert_eq!(r_shared, (3, 4));
        assert_eq!(r3, (27, 32));
        assert_eq!(r5, (459, 512));
        assert_eq!(r7, (3807, 4096));

        // Exact decimal identities (all denominators are powers of 2).
        assert!(((r3.0 as f64) / (r3.1 as f64) - 0.843_75_f64).abs() < 1e-15);
        assert!(((r5.0 as f64) / (r5.1 as f64) - 0.896_484_375_f64).abs() < 1e-15);
        assert!(((r7.0 as f64) / (r7.1 as f64) - 0.929_443_359_375_f64).abs() < 1e-15);

        // Strictly increasing in exact cross-multiplied integer arithmetic.
        assert!(r_shared.0 * r3.1 < r3.0 * r_shared.1);
        assert!(r3.0 * r5.1 < r5.0 * r3.1);
        assert!(r5.0 * r7.1 < r7.0 * r5.1);
    }

    #[test]
    fn pc06_docking_cells_and_boundary() {
        let reg = load_live_register();
        let pc06 = reg.get("SRC-CHK-06").expect("SRC-CHK-06");
        let total = parse_u64_fig(pc06, "cells_total");
        let admitted = parse_u64_fig(pc06, "cells_admitted");
        let excluded = parse_u64_fig(pc06, "cells_excluded");
        let boundary = parse_u64_fig(pc06, "cells_on_boundary");
        let lp_agreed = parse_u64_fig(pc06, "lp_checks_agreed");

        assert_eq!(total, 561);
        assert_eq!(admitted, 344);
        assert_eq!(excluded, 217);
        assert_eq!(boundary, 9);
        assert_eq!(lp_agreed, 51);
        assert_eq!(admitted + excluded, total);

        // Boundary formula: ε < (U + 1/2)/4 with strict inequality (equality excluded).
        // At U = 3/4: (3/4 + 1/2) / 4 = (5/4) / 4 = 5/16.
        let u_num: i64 = 3;
        let u_den: i64 = 4;
        // (u_num / u_den + 1/2) / 4 = (2*u_num + u_den) / (8*u_den)
        let bound_num = 2 * u_num + u_den; // 10
        let bound_den = 8 * u_den; // 32
        // 10/32 == 5/16
        assert_eq!(bound_num * 16, 5 * bound_den);
        // Strict inequality: a cell at ε = 5/16 is excluded (not admitted).
        let cell_admitted_at_equality = 5 * bound_den < bound_num * 16;
        assert!(!cell_admitted_at_equality);

        // Negative control: 560 of 561 cells must be `Differs`, never rounded to agreement.
        assert_eq!(compare_exact_count(total, 561), PlanCheckStatus::Reproduced);
        assert_eq!(compare_exact_count(total, 560), PlanCheckStatus::Differs);
    }

    #[test]
    fn pc08_pc09_residual_and_ceiling() {
        let reg = load_live_register();
        let pc08 = reg.get("SRC-CHK-08").expect("SRC-CHK-08");
        let pc09 = reg.get("SRC-CHK-09").expect("SRC-CHK-09");

        assert_eq!(parse_u64_fig(pc08, "intervals_matched_per_arm"), 20);
        assert_eq!(parse_u64_fig(pc08, "bad_certificates_rejected"), 6);
        let median_warm = parse_f64_fig(pc08, "median_time_ratio_warm");
        let median_cold = parse_f64_fig(pc08, "median_time_ratio_cold");
        assert!((median_warm - 1.345_f64).abs() < 1e-12);
        assert!((median_cold - 1.088_f64).abs() < 1e-12);

        let spec_full = parse_f64_fig(pc09, "specialized_full_median");
        let spec_solve = parse_f64_fig(pc09, "specialized_solve_only_median");
        let residual = parse_f64_fig(pc09, "non_solver_residual");
        let comp_full = parse_f64_fig(pc09, "composed_full_median");
        let ceiling = parse_f64_fig(pc09, "zero_cost_solver_ceiling_warm");

        // Exact subtraction in tenths of µs: 610.1 - 34.4 = 575.7 µs.
        assert_eq!(
            (spec_full * 10.0).round() as i64 - (spec_solve * 10.0).round() as i64,
            (residual * 10.0).round() as i64
        );
        assert!((residual - 575.7_f64).abs() < 1e-12);

        // Zero-cost solver ceiling: 842.8 / 575.7 = 1.4639569... -> 1.4640 to four decimal places.
        let computed_ceiling = comp_full / residual;
        assert!(
            (computed_ceiling - 1.4640_f64).abs() < 0.0001_f64,
            "842.8 / 575.7 = {computed_ceiling:.6}"
        );
        assert!((ceiling - 1.4640_f64).abs() < 1e-12);
        validate_pusher_ceiling(comp_full, spec_full, spec_solve, ceiling)
            .expect("recorded ceiling 1.4640 must validate");

        // Median of per-fixture ratios (1.345) is NOT equal to ratio of medians (842.8 / 610.1 = 1.3814...).
        let ratio_of_medians = comp_full / spec_full;
        assert!(
            (median_warm - ratio_of_medians).abs() > 0.03_f64,
            "1.345 and 842.8 / 610.1 ({ratio_of_medians:.4}) must be distinct"
        );

        // Negative control: withdrawn derivation 1.345 / 0.94 ≈ 1.43 must fail and name `842.8 ÷ 575.7`.
        let withdrawn_143 = 1.345_f64 / 0.94_f64;
        let err = validate_pusher_ceiling(comp_full, spec_full, spec_solve, withdrawn_143)
            .expect_err("withdrawn ceiling 1.43 (1.345 / 0.94) must be refused");
        assert!(
            err.contains("842.8 ÷ 575.7"),
            "error must name 842.8 ÷ 575.7, got: {err}"
        );
    }

    #[test]
    fn pc10_label_frontier_step() {
        let reg = load_live_register();
        let pc10 = reg.get("SRC-CHK-10").expect("SRC-CHK-10");
        let f1 = parse_rational_fig(pc10, "frontier_1_early_label");
        let f2 = parse_rational_fig(pc10, "frontier_2_early_labels");
        let f3 = parse_rational_fig(pc10, "frontier_3_early_labels");

        assert_eq!(f1, (3, 32));
        assert_eq!(f2, (7, 32));
        assert_eq!(f3, (11, 32));
        // Step is exactly 4/32 mm per additional early label.
        assert_eq!(f2.0 - f1.0, 4);
        assert_eq!(f3.0 - f2.0, 4);
    }

    #[test]
    fn pc15_sill_counts() {
        let reg = load_live_register();
        let pc15 = reg.get("SRC-CHK-15").expect("SRC-CHK-15");
        let total = parse_u64_fig(pc15, "cases_total");
        let agree = parse_u64_fig(pc15, "cases_agree");
        let dynamic_only = parse_u64_fig(pc15, "static_rejections_succeed_dynamically");

        assert_eq!(total, 156);
        assert_eq!(agree, 94);
        assert_eq!(dynamic_only, 62);
        assert_eq!(agree + dynamic_only, total);
    }

    #[test]
    fn pc17_share_15_4_percent() {
        let reg = load_live_register();
        let pc17 = reg.get("SRC-CHK-17").expect("SRC-CHK-17");
        let changed = parse_u64_fig(pc17, "labels_changed");
        let total = parse_u64_fig(pc17, "labels_total");

        assert_eq!(changed, 24);
        assert_eq!(total, 156);
        let pct = (changed as f64) / (total as f64) * 100.0_f64;
        assert!(
            ((pct * 10.0).round() / 10.0 - 15.4_f64).abs() < 1e-12,
            "24 / 156 = {pct:.4}% must round to 15.4%"
        );
    }

    #[test]
    fn pc18_reachable_verdicts_2145() {
        let reg = load_live_register();
        let pc18 = reg.get("SRC-CHK-18").expect("SRC-CHK-18");
        let n = parse_u64_fig(pc18, "sample_size_n");
        let total = parse_u64_fig(pc18, "count_pairs_total");
        let promote = parse_u64_fig(pc18, "verdict_promote");
        let inferior = parse_u64_fig(pc18, "verdict_inferior");
        let inconclusive = parse_u64_fig(pc18, "verdict_inconclusive");
        let tie = parse_u64_fig(pc18, "verdict_tie");
        let first_tie_n = parse_u64_fig(pc18, "tie_first_reachable_n");

        assert_eq!(n, 64);
        assert_eq!(total, (n + 2) * (n + 1) / 2);
        assert_eq!(total, 2_145);
        assert_eq!(promote, 521);
        assert_eq!(inferior, 521);
        assert_eq!(inconclusive, 1_103);
        assert_eq!(tie, 0);
        assert_eq!(promote + inferior + inconclusive + tie, total);
        assert_eq!(first_tie_n, 86);
    }

    #[test]
    fn pc25_paving_cells() {
        let reg = load_live_register();
        let pc25 = reg.get("SRC-CHK-25").expect("SRC-CHK-25");
        assert_eq!(parse_u64_fig(pc25, "grid_rows"), 81);
        assert_eq!(parse_u64_fig(pc25, "grid_cols"), 31);
        assert_eq!(parse_u64_fig(pc25, "grid_mismatches"), 0);

        let inner = parse_u64_fig(pc25, "paving_inner_cells");
        let unresolved = parse_u64_fig(pc25, "paving_unresolved_cells");
        let excluded = parse_u64_fig(pc25, "paving_excluded_cells");
        assert_eq!(inner, 1);
        assert_eq!(unresolved, 3);
        assert_eq!(excluded, 8);
        assert_eq!(inner + unresolved + excluded, 12);

        assert!((parse_f64_fig(pc25, "binomial_bound_alpha1_3") - 0.0432).abs() < 1e-12);
        assert!((parse_f64_fig(pc25, "binomial_bound_alpha1_4") - 0.0504).abs() < 1e-12);
        assert!((parse_f64_fig(pc25, "binomial_bound_alpha2_2") - 0.0425).abs() < 1e-12);
        assert!((parse_f64_fig(pc25, "binomial_bound_alpha2_3") - 0.0505).abs() < 1e-12);
    }

    #[test]
    fn pc01_pc14_pc16_pc19_pc21_pc22_consistency() {
        let reg = load_live_register();

        // PC-01
        let pc01 = reg.get("SRC-CHK-01").expect("SRC-CHK-01");
        assert_eq!(parse_u64_fig(pc01, "states_agreed"), 11_520);
        assert_eq!(parse_u64_fig(pc01, "states_total"), 11_520);
        assert_eq!(parse_rational_fig(pc01, "half_width"), (3, 14));
        assert_eq!(parse_u64_fig(pc01, "weak_screen_false_accepts"), 1_596);

        // PC-14
        let pc14 = reg.get("SRC-CHK-14").expect("SRC-CHK-14");
        assert_eq!(parse_u64_fig(pc14, "rows_total"), 65_536);
        assert_eq!(parse_u64_fig(pc14, "unguarded_f32_false_admissions"), 452);
        assert_eq!(
            parse_u64_fig(pc14, "unguarded_f32_false_exclusions"),
            23_438
        );
        assert_eq!(parse_u64_fig(pc14, "guarded_fallback_final_errors"), 0);
        assert_eq!(parse_u64_fig(pc14, "exact_integer_errors"), 0);

        // PC-16: stability flips across sampled-loop models.
        let pc16 = reg.get("SRC-CHK-16").expect("SRC-CHK-16");
        let r_target = parse_f64_fig(pc16, "spectral_radius_target_current_ff");
        let r_meas = parse_f64_fig(pc16, "spectral_radius_measured_current_ff");
        let r_inst_d = parse_f64_fig(pc16, "spectral_radius_instantaneous_damped");
        let r_inst_u = parse_f64_fig(pc16, "spectral_radius_instantaneous_undamped");
        let r_exp = parse_f64_fig(pc16, "spectral_radius_explicit_0_5ms");
        let r_exact = parse_f64_fig(pc16, "spectral_radius_exact_0_5ms");
        assert!((r_target - 1.4820).abs() < 1e-12 && r_target > 1.0);
        assert!((r_meas - 0.9207).abs() < 1e-12 && r_meas < 1.0);
        assert!((r_inst_d - 2.6917).abs() < 1e-12 && (r_inst_u - 2.7075).abs() < 1e-12);
        assert!(r_inst_u > r_inst_d);
        assert!((r_exp - 1.497).abs() < 1e-12 && r_exp > 1.0);
        assert!((r_exact - 0.921).abs() < 1e-12 && r_exact < 1.0);

        // PC-19: typed upper bound confirmation_rate <= 0.18 at true ratio 10.
        let pc19 = reg.get("SRC-CHK-19").expect("SRC-CHK-19");
        assert!((parse_f64_fig(pc19, "confirmation_rate_upper_bound") - 0.18).abs() < 1e-12);
        assert_eq!(parse_u64_fig(pc19, "true_ratio"), 10);

        // PC-21: 201 poses, raw [3e4, 1e5], scaled [2e3, 9e3].
        let pc21 = reg.get("SRC-CHK-21").expect("SRC-CHK-21");
        assert_eq!(parse_u64_fig(pc21, "poses_total"), 201);
        assert_eq!(parse_u64_fig(pc21, "kappa2_raw_min"), 30_000);
        assert_eq!(parse_u64_fig(pc21, "kappa2_raw_max"), 100_000);
        assert_eq!(parse_u64_fig(pc21, "kappa2_scaled_min"), 2_000);
        assert_eq!(parse_u64_fig(pc21, "kappa2_scaled_max"), 9_000);

        // PC-22: 410,000 steps/s CPU rate (distinct from incumbent 410 s training time).
        let pc22 = reg.get("SRC-CHK-22").expect("SRC-CHK-22");
        let cpu_fig = figure_by_name(pc22, "cpu_incumbent_rate");
        assert_eq!(parse_u64_fig(pc22, "cpu_incumbent_rate"), 410_000);
        assert_eq!(cpu_fig.unit, "steps/s");
    }

    #[test]
    fn limits_present_on_archive_record() {
        let reg = load_live_register();
        let rec = reg
            .get("SRC-REC-05")
            .expect("SRC-REC-05 archive record must exist");
        assert_eq!(rec.limits.len(), 3, "SRC-REC-05 must store all 3 limits");
        for (actual, expected) in rec.limits.iter().zip(EXPECTED_LIMITS) {
            assert_eq!(actual, expected);
        }

        // Generated docs/SOURCES.md must also print all three limits lines.
        let summary_path = sources_root().join("docs/SOURCES.md");
        if summary_path.is_file() || std::env::var_os("FROB_LINT_ROOT").is_none() {
            let summary =
                fs::read_to_string(&summary_path).expect("docs/SOURCES.md must be readable");
            for expected in EXPECTED_LIMITS {
                assert!(
                    summary.contains(expected),
                    "docs/SOURCES.md must render recorded archive limit: {expected}"
                );
            }
        }
    }

    #[test]
    fn plan_check_flag_follows_supplied_status() {
        let path = sources_root().join("registries/sources.toml");

        // 1. No status supplied -> fail-closed (`reread_before_gate = true`) on all 25 checks.
        let reg_default = load(&path).expect("load default");
        for (id, _) in EXPECTED_TABLE_ORDER {
            let rec = reg_default.get(id).expect("plan-check record exists");
            assert!(
                rec.readings[0].reread_before_gate && !rec.readings[0].may_cite_without_reading,
                "{id} must fail closed when no status callback is supplied"
            );
        }

        // 2. Supplied `NotRun` -> flagged.
        let not_run = |_: &str| PlanCheckStatus::NotRun;
        let reg_nr = load_with_options(
            &path,
            &LoadOptions {
                plan_check_status: Some(&not_run),
                ..LoadOptions::default()
            },
        )
        .expect("load NotRun");
        assert!(reg_nr.get("SRC-CHK-01").expect("SRC-CHK-01").readings[0].reread_before_gate);
        assert!(reg_nr.get("SRC-CHK-14").expect("SRC-CHK-14").readings[0].reread_before_gate);

        // 3. Supplied `Differs` -> flagged.
        let differs = |_: &str| PlanCheckStatus::Differs;
        let reg_diff = load_with_options(
            &path,
            &LoadOptions {
                plan_check_status: Some(&differs),
                ..LoadOptions::default()
            },
        )
        .expect("load Differs");
        assert!(reg_diff.get("SRC-CHK-01").expect("SRC-CHK-01").readings[0].reread_before_gate);

        // 4. Supplied `Reproduced` for `SRC-CHK-01` only -> SRC-CHK-01 unflagged, SRC-CHK-14 stays flagged.
        let repro_01 = |id: &str| {
            if id == "SRC-CHK-01" {
                PlanCheckStatus::Reproduced
            } else {
                PlanCheckStatus::NotRun
            }
        };
        let reg_repro = load_with_options(
            &path,
            &LoadOptions {
                plan_check_status: Some(&repro_01),
                ..LoadOptions::default()
            },
        )
        .expect("load Reproduced");
        let r01 = &reg_repro.get("SRC-CHK-01").expect("SRC-CHK-01").readings[0];
        assert!(r01.may_cite_without_reading && !r01.reread_before_gate);
        let r14 = &reg_repro.get("SRC-CHK-14").expect("SRC-CHK-14").readings[0];
        assert!(!r14.may_cite_without_reading && r14.reread_before_gate);
    }
}

mod references_and_unverified {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};

    use frob_core::json::{Limits, admit};
    use frob_core::registry::sources::{
        LoadOptions, ReadingMark, SourceErrorCode, SourceKind, SourceRecord, SourceRegister,
        UnverifiedStatus, load, parse_str,
    };

    const EXPECTED_GROUP_COUNTS: [(&str, usize); 5] = [
        ("carried", 18),
        ("mission-and-synthesis", 14),
        ("numerics", 4),
        ("scene-and-sensing", 6),
        ("control", 1),
    ];

    const EXPECTED_NV_IDS: [&str; 13] = [
        "NV-01", "NV-02", "NV-03", "NV-04", "NV-05", "NV-06", "NV-07", "NV-08", "NV-09", "NV-10",
        "NV-11", "NV-12", "NV-13",
    ];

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

    fn reference_records(reg: &SourceRegister) -> Vec<&SourceRecord> {
        reg.sources
            .iter()
            .filter(|s| s.kind == SourceKind::Reference)
            .collect()
    }

    /// Reject any sentence that pairs `"conform"` (including `conforms`, `conformity`,
    /// `conformance`) with the collaborative-robot specification reference.
    fn check_no_conformity_wording(
        doc_path: &str,
        text: &str,
        ref_title: &str,
    ) -> Result<(), String> {
        let title_lc = ref_title.to_lowercase();
        for raw_sentence in text.split(['.', '!', '?', '\n']) {
            let s = raw_sentence.trim();
            if s.is_empty() {
                continue;
            }
            let lc = s.to_lowercase();
            let mentions_spec = lc.contains(&title_lc)
                || lc.contains("collaborative-robot specification")
                || lc.contains("collaborative robot specification")
                || lc.contains("iso/ts 15066");
            if mentions_spec && lc.contains("conform") {
                return Err(format!(
                    "{doc_path}: forbidden conformity wording with context-only collaborative-robot specification: `{s}`"
                ));
            }
        }
        Ok(())
    }

    fn collect_toml_ids(path: &Path) -> BTreeSet<String> {
        let text = fs::read_to_string(path).expect("read registry toml");
        let mut out = BTreeSet::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("id") {
                let rest = rest.trim_start();
                if let Some(after_eq) = rest.strip_prefix('=') {
                    let val = after_eq.trim();
                    if let Some(inner) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
                        && !inner.is_empty()
                    {
                        out.insert(inner.to_owned());
                    }
                }
            }
        }
        out
    }

    fn collect_bead_keys_from_defs(dir: &Path, out: &mut BTreeSet<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                collect_bead_keys_from_defs(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("md")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                && !stem.trim().is_empty()
            {
                out.insert(stem.to_owned());
            }
        }
    }

    fn collect_live_bead_keys(root: &Path) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        let issues_path = root.join(".beads/issues.jsonl");
        if issues_path.is_file() {
            let text = fs::read_to_string(&issues_path).expect("read .beads/issues.jsonl");
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(doc) = admit(trimmed.as_bytes(), &Limits::default()) {
                    let v = doc.value();
                    if let Some(ext) = v.get("external_ref").and_then(|s| s.value.as_str())
                        && !ext.trim().is_empty()
                    {
                        keys.insert(ext.trim().to_owned());
                    }
                    if let Some(title) = v.get("title").and_then(|s| s.value.as_str())
                        && let Some(rest) = title.strip_prefix('[')
                        && let Some((key, _)) = rest.split_once(']')
                        && !key.trim().is_empty()
                    {
                        keys.insert(key.trim().to_owned());
                    }
                }
            }
        } else {
            // Remote RCH workers exclude `.beads/`; fall back to the live staging files under
            // `planning/fable/beads/defs/**/*.md`, which carry every canonical bead key.
            collect_bead_keys_from_defs(&root.join("planning/fable/beads/defs"), &mut keys);
        }
        assert!(
            !keys.is_empty(),
            "bead index must be populated from .beads/issues.jsonl or planning/fable/beads/defs"
        );
        keys
    }

    fn check_settlers_resolve(
        reg: &SourceRegister,
        gates: &BTreeSet<String>,
        opens: &BTreeSet<String>,
        beads: &BTreeSet<String>,
    ) -> Result<(), String> {
        for nv in &reg.unverified {
            for settler in &nv.measured_by {
                let resolved =
                    gates.contains(settler) || opens.contains(settler) || beads.contains(settler);
                if !resolved {
                    return Err(format!(
                        "{}: settler `{settler}` does not resolve in gates.toml, open.toml, or bead graph",
                        nv.id
                    ));
                }
            }
        }
        Ok(())
    }

    fn collect_conformity_scan_files(root: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if let Ok(entries) = fs::read_dir(root.join("crates")) {
            for entry in entries.flatten() {
                let contract = entry.path().join("CONTRACT.md");
                if contract.is_file() {
                    files.push(contract);
                }
            }
        }
        let verbs_toml = root.join("registries/verbs.toml");
        if verbs_toml.is_file() {
            files.push(verbs_toml);
        }
        if let Ok(entries) = fs::read_dir(root.join("schemas/verbs")) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    files.push(p);
                }
            }
        }
        if let Ok(entries) = fs::read_dir(root.join("docs/release")) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    files.push(p);
                }
            }
        }
        files.sort();
        files
    }

    #[test]
    fn forty_three_references_in_five_groups() {
        let reg = load_live_register();
        let refs = reference_records(&reg);
        assert_eq!(
            refs.len(),
            43,
            "registries/sources.toml must contain exactly 43 standard reference records"
        );

        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (idx, r) in refs.iter().enumerate() {
            let expected_id = format!("SRC-REF-{:02}", idx + 1);
            assert_eq!(r.id, expected_id);
            assert!(r.unlocated, "{} must have unlocated = true", r.id);
            assert!(r.locator.is_empty(), "{} must have empty locator", r.id);
            assert_eq!(r.licence, "n/a", "{} must have licence = \"n/a\"", r.id);
            *counts.entry(r.group.as_str()).or_insert(0) += 1;
        }

        assert_eq!(counts.len(), 5, "references must span exactly five groups");
        for (group, expected_count) in EXPECTED_GROUP_COUNTS {
            assert_eq!(
                counts.get(group).copied().unwrap_or(0),
                expected_count,
                "group `{group}` count mismatch"
            );
        }

        // Known answer: Smale's α-theory record stores (13 - 3*sqrt(17))/4 ≈ 0.157671.
        let smale = reg
            .get("SRC-REF-32")
            .expect("SRC-REF-32 (Smale's α-theory) must exist");
        assert!(smale.title.contains("Smale"));
        let alpha_fig = smale.readings[0]
            .figures
            .iter()
            .find(|f| f.name == "alpha_test_constant")
            .expect("Smale's α-theory record must store alpha_test_constant");
        let stored: f64 = alpha_fig
            .value
            .parse()
            .expect("alpha_test_constant must be a valid decimal");
        let exact = (13.0_f64 - 3.0_f64 * 17.0_f64.sqrt()) / 4.0_f64;
        assert!(
            (stored - exact).abs() < 1e-6,
            "stored {stored} must match (13 - 3*sqrt(17))/4 = {exact:.9}"
        );
    }

    #[test]
    fn all_references_have_mark_m() {
        let reg = load_live_register();
        let refs = reference_records(&reg);
        assert_eq!(refs.len(), 43);
        for r in refs {
            assert_eq!(
                r.readings.len(),
                1,
                "{} must carry one recalled reading",
                r.id
            );
            assert_eq!(
                r.readings[0].mark,
                ReadingMark::M,
                "{} reading mark must be M",
                r.id
            );
        }
    }

    #[test]
    fn context_only_reference_is_flagged() {
        let reg = load_live_register();
        let refs = reference_records(&reg);
        let context_refs: Vec<&SourceRecord> =
            refs.into_iter().filter(|r| r.context_only).collect();
        assert_eq!(
            context_refs.len(),
            1,
            "exactly one reference (collaborative-robot technical specification) carries context_only = true"
        );
        let collab = context_refs[0];
        assert_eq!(collab.id, "SRC-REF-43");
        assert_eq!(collab.group, "control");
        assert!(
            collab.title.to_lowercase().contains("collaborative-robot"),
            "unexpected context_only title: {}",
            collab.title
        );
    }

    #[test]
    fn conformity_wording_is_refused() {
        let reg = load_live_register();
        let collab = reg
            .get("SRC-REF-43")
            .expect("SRC-REF-43 collaborative-robot reference must exist");

        // Scan live contracts, verb descriptions, and release templates.
        let root = repo_root();
        let files = collect_conformity_scan_files(&root);
        assert!(
            !files.is_empty(),
            "expected workspace contract/verb files to scan"
        );
        for path in &files {
            let text = fs::read_to_string(path).expect("read scanned contract/verb/template");
            let rel = path
                .strip_prefix(&root)
                .map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
            check_no_conformity_wording(&rel, &text, &collab.title).expect(
                "live contract/verb/template must not claim conformity to collaborative-robot spec",
            );
        }

        // Negative control: fixture sentence claiming conformity to the collaborative-robot spec MUST fail.
        let bad =
            "The energy-budget safety tier conforms to the collaborative-robot specification.";
        let err = check_no_conformity_wording("fixture.md", bad, &collab.title).expect_err(
            "conformity wording with collaborative-robot specification must be refused",
        );
        assert!(
            err.contains("forbidden conformity wording"),
            "unexpected error: {err}"
        );

        let bad_exact_title = format!("This controller conforms to the {}.", collab.title);
        check_no_conformity_wording("fixture_title.md", &bad_exact_title, &collab.title)
            .expect_err("conformity wording with exact SRC-REF-43 title must be refused");
    }

    #[test]
    fn thirteen_unverified() {
        let reg = load_live_register();
        assert_eq!(
            reg.unverified.len(),
            13,
            "registries/sources.toml must contain exactly 13 [[unverified]] records"
        );
        let actual_ids: Vec<&str> = reg.unverified.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(actual_ids, EXPECTED_NV_IDS);
        for nv in &reg.unverified {
            assert_eq!(
                nv.status,
                UnverifiedStatus::Unverified,
                "{} must start with status = \"unverified\"",
                nv.id
            );
            assert!(
                nv.record.is_empty(),
                "{} must have empty record while unverified",
                nv.id
            );
            assert!(!nv.statement.trim().is_empty());
            assert!(!nv.why.trim().is_empty());
        }
    }

    #[test]
    fn each_unverified_names_a_settler() {
        let reg = load_live_register();
        assert_eq!(reg.unverified.len(), 13);
        for nv in &reg.unverified {
            assert!(
                !nv.measured_by.is_empty(),
                "{} must name at least one settling gate, open question, or bead",
                nv.id
            );
        }
        let nv08 = reg
            .unverified
            .iter()
            .find(|u| u.id == "NV-08")
            .expect("NV-08 must exist");
        assert_eq!(nv08.measured_by, vec!["N14b-21", "NAB-28"]);
    }

    #[test]
    fn settlers_resolve() {
        let reg = load_live_register();
        let root = repo_root();
        let gates = collect_toml_ids(&root.join("registries/gates.toml"));
        let opens = collect_toml_ids(&root.join("registries/open.toml"));
        let beads = collect_live_bead_keys(&root);

        check_settlers_resolve(&reg, &gates, &opens, &beads)
            .expect("every NV-01..NV-13 measured_by settler must resolve");

        // Confirm NV-08 resolves specifically to beads N14b-21 and NAB-28.
        assert!(beads.contains("N14b-21"), "bead N14b-21 must exist");
        assert!(beads.contains("NAB-28"), "bead NAB-28 must exist");

        // Negative control: unknown settler id is refused.
        let bad_toml = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[unverified]]
id = "NV-99"
statement = "Synthetic unknown settler"
why = "Negative control"
measured_by = ["GATE-NONEXISTENT-99"]
status = "unverified"
record = ""
"#;
        let bad_reg = parse_str(bad_toml, "bad_settler.toml", &LoadOptions::default())
            .expect("synthetic fixture parses");
        let err = check_settlers_resolve(&bad_reg, &gates, &opens, &beads)
            .expect_err("unknown settler must be refused");
        assert!(
            err.contains("GATE-NONEXISTENT-99"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn status_change_requires_record() {
        for bad_status in ["measured", "read", "withdrawn"] {
            let body = format!(
                r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[unverified]]
id = "NV-01"
statement = "Absolute MuJoCo Warp or Newton throughput on an RTX 4090"
why = "The published absolute figures are for an RTX 6000 Ada and an RTX 5090"
measured_by = ["GATE-SPARK-21"]
status = "{bad_status}"
record = ""
"#
            );
            let err = parse_str(&body, "nv01_no_record.toml", &LoadOptions::default())
                .expect_err("status change without record must fail");
            assert_eq!(err.code, SourceErrorCode::UnverifiedStatusWithoutRecord);
            assert_eq!(err.code_str(), "src.unverified-status-without-record");
        }

        // Supplying a settling record admits the status change.
        let ok_body = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[unverified]]
id = "NV-01"
statement = "Absolute MuJoCo Warp or Newton throughput on an RTX 4090"
why = "The published absolute figures are for an RTX 6000 Ada and an RTX 5090"
measured_by = ["GATE-SPARK-21"]
status = "measured"
record = "GATE-SPARK-21"
"#;
        let ok_reg =
            parse_str(ok_body, "nv01_measured.toml", &LoadOptions::default()).expect("valid load");
        assert_eq!(ok_reg.unverified[0].status, UnverifiedStatus::Measured);
        assert_eq!(ok_reg.unverified[0].record, "GATE-SPARK-21");
    }

    #[test]
    fn references_need_reading_before_gate() {
        let reg = load_live_register();
        let refs = reference_records(&reg);
        assert_eq!(refs.len(), 43);
        for r in refs {
            assert!(
                r.readings[0].reread_before_gate && !r.readings[0].may_cite_without_reading,
                "reference {} (mark M, no confirmed reread) must require reread_before_gate",
                r.id
            );
        }
    }

    #[test]
    fn public_register_has_no_r_or_m_reading() {
        let reg = load_live_register();
        let public_sources: Vec<&SourceRecord> = reg
            .sources
            .iter()
            .filter(|s| s.kind == SourceKind::Public)
            .collect();
        assert!(
            !public_sources.is_empty(),
            "public source register must be populated"
        );
        for s in public_sources {
            for (idx, r) in s.readings.iter().enumerate() {
                assert!(
                    !matches!(r.mark, ReadingMark::R | ReadingMark::M),
                    "public source {} reading[{idx}] unexpectedly carries mark {}",
                    s.id,
                    r.mark.as_str()
                );
            }
        }
    }
}

mod local {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use frob_core::registry::sources::{
        LoadOptions, ReadingMark, SourceErrorCode, SourceFigure, SourceKind, SourceRecord,
        SourceRegister, load, parse_str,
    };
    use frob_core::registry::toml::{self, Value as TomlValue};

    const EXPECTED_TOPICS: [&str; 13] = [
        "frankensim plans and repository files",
        "frankensim crates",
        "frankentorch",
        "franken_numpy",
        "frankensympy",
        "franken_lean",
        "fastmcp_rust",
        "mcp_agent_mail_rust",
        "asupersync",
        "other siblings",
        "workspace rules",
        "this machine",
        "planning records",
    ];

    const RECORDED_COMMITS: [(&str, &str); 5] = [
        ("frankensim", "483d09c682"),
        ("franken_lean", "4426f8ea7"),
        ("fastmcp_rust", "117388bc"),
        ("frankentorch", "8165d6a18028"),
        ("franken_drone_geometry_reconstruction", "db45703afc5e"),
    ];

    const FORBIDDEN_DEFECT_CRATES: [&str; 2] = ["fs-g1-train", "fs-cmaes-viz-wasm"];

    /// Exact frozen `(locator, covers)` pairs for all 195 `kind = "local"` records of `NAB-11`.
    const FROZEN_LOCAL_PAIRS: [(&str, &str); 195] = [
        (
            "frankensim:COMPREHENSIVE_PLAN_FOR_FRANKENSIM.md",
            "whole file",
        ),
        (
            "frankensim:COMPREHENSIVE_ADDENDUM_TO_FRANKENSIM_PLAN.md",
            "whole file",
        ),
        (
            "frankensim:COMPREHENSIVE_BRIDGE_PLAN_FOR_FRANKENSIM.md",
            "whole file",
        ),
        (
            "frankensim:COMPREHENSIVE_PLAN_TO_EXTEND_FRANKENSIM_TO_NEW_DOMAINS.md",
            "whole file",
        ),
        (
            "frankensim:COMPREHENSIVE_PLAN_FOR_REAL_TIME_WRIGHT_FLYER_SIM_WITH_FRANKENSIM.md",
            "whole file",
        ),
        ("frankensim:AGENTS.md", "whole file"),
        ("frankensim:README.md", "whole file"),
        ("frankensim:docs/ACCELERATOR_DOCTRINE.md", "whole file"),
        ("frankensim:Cargo.toml", "whole file"),
        ("frankensim:Cargo.lock", "whole file"),
        ("frankensim:rust-toolchain.toml", "whole file"),
        ("frankensim:constellation.lock", "whole file"),
        ("frankensim:capability-maturity.json", "whole file"),
        ("frankensim:unsafe-capsules.json", "whole file"),
        ("frankensim:crates/fs-ga/src/lie.rs", "whole file"),
        (
            "frankensim:crates/fs-ga/src/lie_differential.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-ga/src/lie_opt.rs", "whole file"),
        ("frankensim:crates/fs-mbd/src/articulated.rs", "whole file"),
        (
            "frankensim:crates/fs-mbd/src/articulated/generalized.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-mbd/src/articulated/point_motion.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-mbd/src/point_motion.rs", "whole file"),
        ("frankensim:crates/fs-mbd/src/robot_models.rs", "whole file"),
        (
            "frankensim:crates/fs-mbd/src/planar_drive.rs",
            "lines 117–133",
        ),
        (
            "frankensim:crates/fs-mbd/src/articulated_contacts.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-mbd/src/articulated_contacts/step.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-mbd/src/articulated_contacts/step/sustained.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-mbd",
            "module tri_wheel_cluster, as read",
        ),
        ("frankensim:crates/fs-mbd/CONTRACT.md", "whole file"),
        (
            "frankensim:crates/fs-mbd-material/src/geometry.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-contact/CONTRACT.md", "whole file"),
        (
            "frankensim:crates/fs-contact/src/broad_phase.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-contact/src/sustained/solve.rs",
            "line 26",
        ),
        (
            "frankensim:crates/fs-contact",
            "module frictional_multicontact, as read",
        ),
        (
            "frankensim:crates/fs-contact",
            "module certified_ccd, as read",
        ),
        (
            "frankensim:crates/fs-time/src/hybrid_sensitivity.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-query/src/convex.rs", "whole file"),
        ("frankensim:crates/fs-scene/src/lib.rs", "whole file"),
        ("frankensim:crates/fs-tribo/src/lib.rs", "whole file"),
        (
            "frankensim:crates/fs-tribo/src/stribeck_friction.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-orbit", "crate surface, as read"),
        ("frankensim:crates/fs-spectral/src/floquet.rs", "whole file"),
        ("frankensim:crates/fs-symmetry/src/lib.rs", "whole file"),
        ("frankensim:crates/fs-ports/src/component.rs", "line 52"),
        (
            "frankensim:crates/fs-phs/src/interconnection.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-phs/src/circuit.rs", "whole file"),
        (
            "frankensim:crates/fs-phs/src/circuit/battery.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-control/Cargo.toml", "whole file"),
        (
            "frankensim:crates/fs-control/src/synchronous.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-control/src/thermal.rs", "whole file"),
        ("frankensim:crates/fs-em/src/winding.rs", "whole file"),
        ("frankensim:crates/fs-matdb/src/lib.rs", "whole file"),
        ("frankensim:crates/fs-qty/src/lib.rs", "lines 20–21"),
        ("frankensim:crates/fs-qty/src/parse.rs", "whole file"),
        ("frankensim:crates/fs-ir/src/lib.rs", "whole file"),
        ("frankensim:crates/fs-eproc/CONTRACT.md", "whole file"),
        ("frankensim:crates/fs-eproc/src/bernoulli.rs", "whole file"),
        ("frankensim:crates/fs-eproc/src/hardening.rs", "whole file"),
        (
            "frankensim:crates/fs-eproc/tests/conformal_shift_receipt.rs",
            "whole file",
        ),
        ("frankensim:crates/fs-race/CONTRACT.md", "whole file"),
        ("frankensim:crates/fs-race/tests/battery.rs", "whole file"),
        ("frankensim:crates/fs-voi/CONTRACT.md", "whole file"),
        ("frankensim:crates/fs-uq/src/mlmc.rs", "whole file"),
        (
            "frankensim:crates/fs-uq/src/product_importance.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-uq/src/product_importance/proposal.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-uq/src/product_shapley.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-uq",
            "module product_mlmc_allocation, as read",
        ),
        (
            "frankensim:crates/fs-uq",
            "module product_control_variate, as read",
        ),
        ("frankensim:crates/fs-uq", "module product_copula, as read"),
        ("frankensim:crates/fs-archive", "crate surface, as read"),
        ("frankensim:crates/fs-bo", "crate surface, as read"),
        ("frankensim:crates/fs-dfo", "crate surface, as read"),
        ("frankensim:crates/fs-ascent", "crate surface, as read"),
        ("frankensim:crates/fs-recompute/CONTRACT.md", "whole file"),
        ("frankensim:crates/fs-package", "crate surface, as read"),
        ("frankensim:crates/fs-checker", "crate surface, as read"),
        ("frankensim:crates/fs-sos/src/lib.rs", "whole file"),
        ("frankensim:crates/fs-sos/src/roa.rs", "whole file"),
        ("frankensim:crates/fs-ivl", "crate surface, as read"),
        ("frankensim:crates/fs-regime", "crate surface, as read"),
        ("frankensim:crates/fs-adjoint", "crate surface, as read"),
        ("frankensim:crates/fs-ad/src/ift.rs", "whole file"),
        ("frankensim:crates/fs-ad/src/gradcheck.rs", "whole file"),
        ("frankensim:crates/fs-surrogate", "crate surface, as read"),
        ("frankensim:crates/fs-assimilate", "crate surface, as read"),
        ("frankensim:crates/fs-asbuilt", "crate surface, as read"),
        ("frankensim:crates/fs-topopt", "crate surface, as read"),
        ("frankensim:crates/fs-topols", "crate surface, as read"),
        ("frankensim:crates/fs-toleralloc", "crate surface, as read"),
        ("frankensim:crates/fs-geocon", "crate surface, as read"),
        ("frankensim:crates/fs-fab", "crate surface, as read"),
        ("frankensim:crates/fs-io", "crate surface, as read"),
        ("frankensim:crates/fs-mesh", "crate surface, as read"),
        ("frankensim:crates/fs-solid/src/rod.rs", "whole file"),
        ("frankensim:crates/fs-material", "crate surface, as read"),
        ("frankensim:crates/fs-lbm/src/lib.rs", "whole file"),
        ("frankensim:crates/fs-couple", "crate surface, as read"),
        ("frankensim:crates/fs-la/build.rs", "whole file"),
        ("frankensim:crates/fs-exec/Cargo.toml", "whole file"),
        ("frankensim:crates/fs-tilelang/src/lib.rs", "whole file"),
        (
            "frankensim:crates/fs-conform",
            "crate surface, as read (a converter-conformance kit, not conformal prediction)",
        ),
        ("frankensim:crates/fs-g1-train/src/ppo.rs", "lines 253–345"),
        (
            "frankensim:crates/fs-g1-train/src/standin_env.rs",
            "whole file",
        ),
        (
            "frankensim:crates/fs-cmaes-viz-wasm/src/g1_walking.rs",
            "whole file",
        ),
        (
            "frankensim:apps/instrument-lab/render-gpu/README.md",
            "whole file",
        ),
        (
            "frankensim:apps/instrument-lab/render-gpu-piano/src/kernel.h",
            "whole file",
        ),
        (
            "frankensim:apps/instrument-lab/render-gpu-piano/src/cuda.rs",
            "whole file",
        ),
        (
            "frankensim:apps/instrument-lab/render-gpu-piano/src/metal.rs",
            "whole file",
        ),
        (
            "frankensim:apps/instrument-lab/render-gpu-piano/src/emulate.rs",
            "whole file",
        ),
        (
            "frankentorch:crates/ft-kernel-metal/src/compute.rs",
            "whole file",
        ),
        (
            "frankentorch:crates/ft-kernel-metal/src/lib.rs",
            "whole file",
        ),
        (
            "frankentorch:crates/ft-kernel-metal/Cargo.toml",
            "whole file",
        ),
        (
            "frankentorch:crates/ft-core/src/lib.rs",
            "lines 397 and 2460",
        ),
        ("frankentorch:crates/ft-api", "crate surface, as read"),
        ("frankentorch:crates/ft-dispatch", "crate surface, as read"),
        ("frankentorch:crates/ft-nn", "crate surface, as read"),
        ("frankentorch:crates/ft-optim", "crate surface, as read"),
        ("frankentorch:crates/ft-serialize", "crate surface, as read"),
        ("frankentorch:crates/ft-autograd", "crate surface, as read"),
        ("frankentorch:docs/planning/FEATURE_PARITY.md", "whole file"),
        (
            "franken_numpy:crates/fnp-ndarray/src/lib.rs",
            "lines 258 and 390",
        ),
        ("franken_numpy:crates/fnp-io", "crate surface, as read"),
        ("franken_numpy:crates/fnp-linalg", "crate surface, as read"),
        ("franken_numpy:", "README and manifests"),
        ("frankensympy:README.md", "whole file"),
        (
            "frankensympy:COMPREHENSIVE_PLAN_FOR_FRANKENSYMPY.md",
            "whole file",
        ),
        ("frankensympy:Cargo.toml", "lines 95–96"),
        ("frankensympy:rust-toolchain.toml", "whole file"),
        (
            "frankensympy:crates/fsym-calculus/src/sparse_jacobian.rs",
            "whole file",
        ),
        (
            "frankensympy:crates/fsym-calculus/src/compile.rs",
            "whole file",
        ),
        (
            "frankensympy:crates/fsym-formal/src/checker.rs",
            "whole file",
        ),
        (
            "frankensympy:crates/fsym-formal/src/envelope.rs",
            "whole file",
        ),
        (
            "frankensympy:crates/fsym-solvers/src/real_rur.rs",
            "whole file",
        ),
        (
            "frankensympy:crates/fsym-polys/src/groebner.rs",
            "whole file",
        ),
        ("franken_lean:README.md", "whole file"),
        ("franken_lean:IMPLEMENTATION_STATUS.md", "whole file"),
        ("franken_lean:CERTIFICATE_FORMAT.md", "whole file"),
        ("franken_lean:CARTRIDGE_FORMAT.md", "whole file"),
        ("franken_lean:SUITE.lock", "whole file"),
        (
            "franken_lean:",
            "S26 conformance receipt (per-module results)",
        ),
        ("franken_lean:crates/fln-checker/src/admit.rs", "whole file"),
        (
            "franken_lean:crates/fln-checker/src/policy.rs",
            "whole file",
        ),
        ("franken_lean:crates/fln-kernel/src/lib.rs", "whole file"),
        ("franken_lean:crates/fln-verdict", "crate surface, as read"),
        ("franken_lean:crates/fln-anvil", "crate surface, as read"),
        ("fastmcp_rust:Cargo.toml", "whole file"),
        ("fastmcp_rust:rust-toolchain.toml", "whole file"),
        ("fastmcp_rust:LICENSE", "whole file"),
        ("fastmcp_rust:README.md", "whole file"),
        ("fastmcp_rust:UPGRADE_LOG.md", "whole file"),
        ("fastmcp_rust:crates/fastmcp/src/lib.rs", "whole file"),
        (
            "fastmcp_rust:crates/fastmcp-macros/src/lib.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-server/src/handler.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-server/src/builder.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-server/src/router.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-server/src/lib.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-protocol/src/types.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-protocol/src/messages.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-core/src/context.rs",
            "whole file",
        ),
        (
            "fastmcp_rust:crates/fastmcp-transport/src/lib.rs",
            "whole file",
        ),
        ("mcp_agent_mail_rust:Cargo.toml", "whole file"),
        ("mcp_agent_mail_rust:Cargo.lock", "whole file"),
        (
            "mcp_agent_mail_rust:crates/mcp-agent-mail-server/src/lib.rs",
            "whole file",
        ),
        (
            "mcp_agent_mail_rust:crates/mcp-agent-mail-tools/src/lib.rs",
            "whole file",
        ),
        (
            "mcp_agent_mail_rust:crates/mcp-agent-mail-tools/src/resources.rs",
            "whole file",
        ),
        (
            "mcp_agent_mail_rust:crates/mcp-agent-mail-tools/src/idempotency.rs",
            "whole file",
        ),
        (
            "mcp_agent_mail_rust:crates/mcp-agent-mail-tools/src/messaging.rs",
            "whole file",
        ),
        ("asupersync:", "README and manifests"),
        ("asupersync:src/lab/", "whole file"),
        ("asupersync:src/lab/runtime.rs", "whole file"),
        ("asupersync:src/lab/conformal.rs", "whole file"),
        ("asupersync:franken_kernel/src/lib.rs", "whole file"),
        (
            "frankensqlite:crates/fsqlite-pager/src/s3_fifo.rs",
            "whole file",
        ),
        ("frankenscipy:crates/fsci-opt/src/linprog.rs", "whole file"),
        ("frankenscipy:crates/fsci-opt", "README"),
        ("frankentui:README.md", "whole file"),
        (
            "frankentui:crates/ftui-runtime/Cargo.toml",
            "lines 56 and 81",
        ),
        (
            "franken_threed:COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENTHREED.md",
            "whole file",
        ),
        ("franken_threed:README.md", "whole file"),
        ("franken_threed:DEPENDENCY_ADMISSION.md", "whole file"),
        ("franken_threed:Cargo.toml", "whole file"),
        ("franken_threed:crates/f3d-runtime/Cargo.toml", "whole file"),
        ("frankenjax:crates/fj-egraph", "crate surface, as read"),
        ("frankenjax:crates/fj-egraph", "README"),
        (
            "franken_textiles:COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENTEXTILES.md",
            "whole file",
        ),
        ("franken_textiles:AGENTS.md", "whole file"),
        ("franken_textiles:README.md", "whole file"),
        (
            "franken_textiles:crates/ftx-drape",
            "crate surface, as read",
        ),
        (
            "franken_mining:COMPREHENSIVE_PLAN_FOR_THE_DESIGN_OF_FRANKENMINING.md",
            "whole file",
        ),
        ("franken_mining:AGENTS.md", "whole file"),
        ("franken_mining:franken-stack.lock", "whole file"),
        ("franken_firmware:", "toolchain file"),
        (
            "franken_drone_geometry_reconstruction:",
            "status file and schemas",
        ),
        (
            "franken_surveillance_system:BLENDER_TWIN_INTEGRATION_PLAN.md",
            "whole file",
        ),
        ("~/AGENTS.md", "whole file"),
        ("~/projects/AGENTS.md", "whole file"),
    ];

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

    fn local_records(reg: &SourceRegister) -> Vec<&SourceRecord> {
        reg.sources
            .iter()
            .filter(|s| s.kind == SourceKind::Local)
            .collect()
    }

    fn figure_by_name<'a>(src: &'a SourceRecord, name: &str) -> &'a SourceFigure {
        src.readings
            .iter()
            .flat_map(|r| r.figures.iter())
            .find(|f| f.name == name)
            .expect("expected named figure on record")
    }

    fn parse_u64_fig(src: &SourceRecord, name: &str) -> u64 {
        figure_by_name(src, name)
            .value
            .parse::<u64>()
            .expect("figure value must be an integer")
    }

    fn collect_workspace_manifests(root: &Path) -> Vec<PathBuf> {
        let mut manifests = Vec::new();
        let top = root.join("Cargo.toml");
        if top.is_file() {
            manifests.push(top);
        }
        for sub in ["crates", "annexes"] {
            let dir = root.join(sub);
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path().join("Cargo.toml");
                    if p.is_file() {
                        manifests.push(p);
                    }
                }
            }
        }
        manifests.sort();
        manifests
    }

    /// Check that a Cargo.toml manifest does not declare any forbidden defect-report crate
    /// in any dependency table (`dependencies`, `dev-dependencies`, `build-dependencies`,
    /// `workspace.dependencies`, or target-scoped variants).
    fn check_manifest_has_no_defect_report_dep(path: &str, text: &str) -> Result<(), String> {
        let mut in_dep_section = false;
        for (idx, raw_line) in text.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let header = &line[1..line.len() - 1];
                in_dep_section =
                    header.ends_with("dependencies") || header.contains(".dependencies.");
                continue;
            }
            if in_dep_section {
                for forbidden in FORBIDDEN_DEFECT_CRATES {
                    let key_matches = line
                        .split_once('=')
                        .is_some_and(|(k, _)| k.trim() == forbidden);
                    let pkg_matches = line.contains(&format!("package = \"{forbidden}\""))
                        || line.contains(&format!("/crates/{forbidden}"));
                    if key_matches || pkg_matches {
                        return Err(format!(
                            "{path}:{}: forbidden defect-report crate `{forbidden}` appears in dependencies",
                            idx + 1
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn load_stack_lock_git_revs(root: &Path) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let lock_path = root.join("franken-stack.lock");
        let Ok(bytes) = fs::read(&lock_path) else {
            return out;
        };
        let Ok(tbl) = toml::parse(&bytes) else {
            return out;
        };
        if let Some(arr) = tbl.get("foundation").and_then(TomlValue::as_array) {
            for item in arr {
                if let TomlValue::Table(row) = &item.value
                    && let Some(name) = row.get("name").and_then(TomlValue::as_str)
                    && let Some(rev) = row.get("git_rev").and_then(TomlValue::as_str)
                    && !rev.trim().is_empty()
                {
                    out.insert(name.to_owned(), rev.trim().to_owned());
                }
            }
        }
        out
    }

    #[test]
    fn every_listed_path_has_a_record() {
        let reg = load_live_register();
        let locals = local_records(&reg);
        assert_eq!(locals.len(), FROZEN_LOCAL_PAIRS.len());

        let mut actual_pairs: BTreeSet<(String, String)> = BTreeSet::new();
        for rec in &locals {
            assert_eq!(rec.readings.len(), 1, "{} must have one P reading", rec.id);
            let r = &rec.readings[0];
            assert_eq!(r.mark, ReadingMark::P, "{} mark must be P", rec.id);
            assert!(
                r.reread_before_gate && !r.may_cite_without_reading,
                "local record {} must require reread_before_gate until confirmed at stack-lock commit",
                rec.id
            );
            assert_eq!(rec.licence, "owner", "{} licence must be owner", rec.id);
            assert!(
                actual_pairs.insert((rec.locator.clone(), r.covers.clone())),
                "duplicate (locator, covers) pair on {}",
                rec.id
            );
        }

        let expected_pairs: BTreeSet<(String, String)> = FROZEN_LOCAL_PAIRS
            .iter()
            .map(|(l, c)| ((*l).to_owned(), (*c).to_owned()))
            .collect();
        assert_eq!(actual_pairs, expected_pairs);

        // Spot checks named in NAB-11 test plan.
        assert!(actual_pairs.contains(&(
            "frankensim:crates/fs-ga/src/lie_differential.rs".to_owned(),
            "whole file".to_owned()
        )));
        assert!(actual_pairs.contains(&(
            "frankensim:crates/fs-contact".to_owned(),
            "module certified_ccd, as read".to_owned()
        )));

        // All seven rule-7 phrase records present.
        let rule7_expected = [
            ("franken_numpy:", "README and manifests"),
            ("asupersync:", "README and manifests"),
            (
                "franken_lean:",
                "S26 conformance receipt (per-module results)",
            ),
            ("frankenscipy:crates/fsci-opt", "README"),
            ("frankenjax:crates/fj-egraph", "README"),
            ("franken_firmware:", "toolchain file"),
            (
                "franken_drone_geometry_reconstruction:",
                "status file and schemas",
            ),
        ];
        for (loc, cov) in rule7_expected {
            assert!(
                actual_pairs.contains(&(loc.to_owned(), cov.to_owned())),
                "missing rule-7 phrase record ({loc}, {cov})"
            );
        }

        // All 13 NAB-11 topics present across local, machine, and planning-record kinds.
        let nab11_topics: BTreeSet<&str> = reg
            .sources
            .iter()
            .filter(|s| {
                matches!(
                    s.kind,
                    SourceKind::Local | SourceKind::Machine | SourceKind::PlanningRecord
                )
            })
            .map(|s| s.topic.as_str())
            .collect();
        let expected_topics: BTreeSet<&str> = EXPECTED_TOPICS.into_iter().collect();
        assert_eq!(nab11_topics, expected_topics);
    }

    #[test]
    fn commits_recorded_for_five_repos() {
        let reg = load_live_register();
        let locals = local_records(&reg);
        let expected_map: BTreeMap<&str, &str> = RECORDED_COMMITS.into_iter().collect();

        let mut seen_repos: BTreeSet<&str> = BTreeSet::new();
        for rec in locals {
            if let Some(&expected_commit) = expected_map.get(rec.repo.as_str()) {
                assert_eq!(
                    rec.commit, expected_commit,
                    "{} ({}) must record commit `{expected_commit}`",
                    rec.id, rec.repo
                );
                seen_repos.insert(rec.repo.as_str());
            } else {
                assert!(
                    rec.commit.is_empty(),
                    "{} ({}) had no plan-time commit recorded, got `{}`",
                    rec.id,
                    rec.repo,
                    rec.commit
                );
            }
        }
        assert_eq!(
            seen_repos.len(),
            5,
            "all five repositories with recorded commits must be present"
        );
    }

    #[test]
    fn line_ranges_kept() {
        let reg = load_live_register();
        let locals = local_records(&reg);
        let by_locator: BTreeMap<&str, Vec<&str>> = {
            let mut m: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for rec in locals {
                m.entry(rec.locator.as_str())
                    .or_default()
                    .push(rec.readings[0].covers.as_str());
            }
            m
        };

        let expected_ranges = [
            (
                "frankensim:crates/fs-mbd/src/planar_drive.rs",
                "lines 117–133",
            ),
            (
                "frankensim:crates/fs-contact/src/sustained/solve.rs",
                "line 26",
            ),
            ("frankensim:crates/fs-ports/src/component.rs", "line 52"),
            ("frankensim:crates/fs-qty/src/lib.rs", "lines 20–21"),
            ("frankensim:crates/fs-g1-train/src/ppo.rs", "lines 253–345"),
            (
                "frankentorch:crates/ft-core/src/lib.rs",
                "lines 397 and 2460",
            ),
            (
                "franken_numpy:crates/fnp-ndarray/src/lib.rs",
                "lines 258 and 390",
            ),
            ("frankensympy:Cargo.toml", "lines 95–96"),
            (
                "frankentui:crates/ftui-runtime/Cargo.toml",
                "lines 56 and 81",
            ),
        ];
        for (loc, expected_covers) in expected_ranges {
            let found = by_locator
                .get(loc)
                .expect("expected line-range locator in local sources");
            assert!(
                found.contains(&expected_covers),
                "locator `{loc}` expected covers `{expected_covers}`, got {found:?}"
            );
        }
    }

    #[test]
    fn defect_reports_are_not_dependencies() {
        let reg = load_live_register();
        let defect_locators: BTreeSet<&str> = local_records(&reg)
            .into_iter()
            .filter(|r| r.role == "defect-report")
            .map(|r| r.locator.as_str())
            .collect();
        let expected_defects: BTreeSet<&str> = [
            "frankensim:crates/fs-g1-train/src/ppo.rs",
            "frankensim:crates/fs-g1-train/src/standin_env.rs",
            "frankensim:crates/fs-cmaes-viz-wasm/src/g1_walking.rs",
        ]
        .into_iter()
        .collect();
        assert_eq!(defect_locators, expected_defects);

        let root = repo_root();
        let manifests = collect_workspace_manifests(&root);
        assert!(
            !manifests.is_empty(),
            "expected workspace Cargo.toml manifests"
        );
        for manifest in manifests {
            let text = fs::read_to_string(&manifest).expect("read Cargo.toml");
            let rel = manifest.strip_prefix(&root).map_or_else(
                |_| manifest.display().to_string(),
                |p| p.display().to_string(),
            );
            check_manifest_has_no_defect_report_dep(&rel, &text)
                .expect("workspace manifest must not depend on defect-report crates");
        }

        // Negative control: adding a defect-report crate to a manifest MUST fail.
        let bad_manifest = r#"[package]
name = "frob-bad-fixture"
version = "0.0.1"

[dependencies]
fs-g1-train = { path = "../frankensim/crates/fs-g1-train" }
"#;
        let err = check_manifest_has_no_defect_report_dep("fixture/Cargo.toml", bad_manifest)
            .expect_err("defect-report crate dependency must be refused");
        assert!(err.contains("fs-g1-train"), "unexpected error: {err}");
    }

    #[test]
    fn fs_conform_note_present() {
        let reg = load_live_register();
        let rec = local_records(&reg)
            .into_iter()
            .find(|r| r.locator == "frankensim:crates/fs-conform")
            .expect("frankensim:crates/fs-conform record must exist");
        let combined = format!("{} {}", rec.title, rec.readings[0].covers).to_lowercase();
        assert!(
            combined.contains("converter-conformance kit")
                && combined.contains("not conformal prediction"),
            "fs-conform record must state it is a converter-conformance kit, not conformal prediction: {combined}"
        );
    }

    #[test]
    fn machine_record_values() {
        let reg = load_live_register();
        let mach = reg
            .get("SRC-MACH-01")
            .expect("SRC-MACH-01 machine record must exist");
        assert_eq!(mach.kind, SourceKind::Machine);
        assert_eq!(mach.topic, "this machine");
        assert_eq!(mach.readings.len(), 1);
        assert_eq!(mach.readings[0].mark, ReadingMark::P);
        assert_eq!(
            mach.readings[0].figures.len(),
            6,
            "SRC-MACH-01 must hold exactly six machine figures"
        );
        for fig in &mach.readings[0].figures {
            assert!(
                !fig.unit.trim().is_empty(),
                "machine figure `{}` must have a non-empty unit",
                fig.name
            );
        }

        assert_eq!(figure_by_name(mach, "cpu_cores").value, "36");
        assert_eq!(figure_by_name(mach, "gpu_cores").value, "80");
        assert_eq!(figure_by_name(mach, "metal_version").value, "4");
        assert_eq!(figure_by_name(mach, "unified_memory").value, "256");
        assert_eq!(figure_by_name(mach, "unified_memory").unit, "GB");

        let ws = figure_by_name(mach, "metal_working_set_limit");
        assert!(ws.value.contains("about") && ws.value.contains("222.7"));
        assert_eq!(ws.unit, "GiB");

        let buf = figure_by_name(mach, "metal_largest_single_buffer");
        assert!(buf.value.contains("about") && buf.value.contains("167.0"));
        assert_eq!(buf.unit, "GiB");
    }

    #[test]
    fn audit_counts_add_up() {
        let reg = load_live_register();
        let planning_recs: Vec<&SourceRecord> = reg
            .sources
            .iter()
            .filter(|s| s.kind == SourceKind::PlanningRecord)
            .collect();
        assert_eq!(
            planning_recs.len(),
            5,
            "expected five planning records SRC-REC-01..05"
        );
        for id in [
            "SRC-REC-01",
            "SRC-REC-02",
            "SRC-REC-03",
            "SRC-REC-04",
            "SRC-REC-05",
        ] {
            let rec = reg.get(id).expect("planning record must exist");
            assert_eq!(rec.kind, SourceKind::PlanningRecord);
            assert_eq!(rec.topic, "planning records");
            assert_eq!(rec.readings[0].mark, ReadingMark::P);
        }

        let r1 = reg.get("SRC-REC-01").expect("SRC-REC-01");
        assert_eq!(parse_u64_fig(r1, "hypotheses_total"), 24);
        assert_eq!(parse_u64_fig(r1, "evidence_packs_total"), 23);

        let r2 = reg.get("SRC-REC-02").expect("SRC-REC-02");
        let total = parse_u64_fig(r2, "claims_audited_total");
        let a1 = parse_u64_fig(r2, "first_audit_claims");
        let a2_done = parse_u64_fig(r2, "second_audit_audited");
        let a2_total = parse_u64_fig(r2, "second_audit_total");
        let a2_pending = parse_u64_fig(r2, "second_audit_pending");
        assert_eq!(total, 76);
        assert_eq!(a1, 36);
        assert_eq!(a2_done, 40);
        assert_eq!(a2_total, 58);
        assert_eq!(a2_pending, 18);
        assert_eq!(a1 + a2_done, total);
        assert_eq!(a2_total - a2_done, a2_pending);

        let r3 = reg.get("SRC-REC-03").expect("SRC-REC-03");
        assert_eq!(parse_u64_fig(r3, "primitive_matches"), 18);

        let r4 = reg.get("SRC-REC-04").expect("SRC-REC-04");
        assert_eq!(parse_u64_fig(r4, "decision_families"), 8);
    }

    #[test]
    fn paths_exist_when_siblings_present() {
        let reg = load_live_register();
        let root = repo_root();
        let lock_revs = load_stack_lock_git_revs(&root);

        // Every planning record file under `planning/` must exist in this repository.
        for id in [
            "SRC-REC-01",
            "SRC-REC-02",
            "SRC-REC-03",
            "SRC-REC-04",
            "SRC-REC-05",
        ] {
            let rec = reg.get(id).expect("planning record must exist");
            let file_path = root.join(&rec.locator);
            assert!(
                file_path.is_file(),
                "planning record {id} locator `{}` must exist on disk",
                rec.locator
            );
        }

        // For each local record whose sibling checkout is present under `local_root`,
        // check `git cat-file -e <rev>:<path>` (or disk check for `~/` workspace files).
        // Missing paths produce `src.local-path-gone` review findings without failing this test.
        let local_root = Path::new(&reg.local_root);
        let mut gone_findings: Vec<String> = Vec::new();
        for rec in local_records(&reg) {
            if let Some(rel_home) = rec.locator.strip_prefix("~/") {
                if let Some(home) = std::env::var_os("HOME") {
                    let full = PathBuf::from(home).join(rel_home);
                    if !full.exists() {
                        gone_findings
                            .push(format!("src.local-path-gone: {} ({})", rec.id, rec.locator));
                    }
                }
                continue;
            }
            let Some((repo, rel_raw)) = rec.locator.split_once(':') else {
                continue;
            };
            let rel = rel_raw.trim_end_matches('/');
            if rel.is_empty() || rec.readings[0].covers.starts_with("module ") {
                continue;
            }
            let repo_dir = local_root.join(repo);
            if !repo_dir.join(".git").exists() {
                continue;
            }
            let rev = lock_revs.get(repo).map_or("HEAD", String::as_str);
            let spec = format!("{rev}:{rel}");
            let ok = Command::new("git")
                .args(["-C", &repo_dir.to_string_lossy(), "cat-file", "-e", &spec])
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                gone_findings.push(format!(
                    "src.local-path-gone: {} ({} at {rev})",
                    rec.id, rec.locator
                ));
            }
        }
        // Findings are recorded for the fact-sheet review (N00-16) and never fail this test.
        assert!(
            gone_findings
                .iter()
                .all(|f| f.starts_with("src.local-path-gone:"))
        );
    }

    #[test]
    fn empty_repo_only_for_workspace_files() {
        let reg = load_live_register();
        let empty_repo_locators: BTreeSet<&str> = local_records(&reg)
            .into_iter()
            .filter(|r| r.repo.is_empty())
            .map(|r| r.locator.as_str())
            .collect();
        let expected: BTreeSet<&str> = ["~/AGENTS.md", "~/projects/AGENTS.md"]
            .into_iter()
            .collect();
        assert_eq!(empty_repo_locators, expected);

        // Negative control: a frankensim local record with `repo = ""` must fail
        // `src.local-path-missing-repo`.
        let bad = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-LOC-999"
kind = "local"
topic = "frankensim plans and repository files"
title = "FrankenSim README missing repo"
locator = "frankensim:README.md"
repo = ""
role = "document"
read_on = "2026-11-21"
licence = "owner"

  [[source.reading]]
  mark = "P"
  covers = "whole file"
"#;
        let err = parse_str(bad, "missing_repo.toml", &LoadOptions::default())
            .expect_err("non-home local record with empty repo must fail");
        assert_eq!(err.code, SourceErrorCode::LocalPathMissingRepo);
        assert_eq!(err.code_str(), "src.local-path-missing-repo");
    }
}

mod public_research {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};

    use frob_core::registry::sources::{
        EffectiveMark, FigureHow, LoadOptions, Reading, ReadingMark, RereadEntry, RereadResult,
        SourceKind, SourceRecord, SourceRegister, load, parse_str, reread_digest,
    };

    const TOPIC_1: &str = "Training time, sampling control and agent-driven design loops";
    const TOPIC_2: &str = "Family policies, inheritance, rank agreement and population co-design";
    const TOPIC_3: &str = "Symmetry, equivariance and geometric-algebra policies";
    const TOPIC_4: &str = "Gait orbits, continuation and certificates for control";
    const TOPIC_5: &str = "Mission queries, co-design, synthesis and region certificates";
    const TOPIC_6: &str = "Studies, rare events, requirements and attribution";
    const TOPIC_7: &str = "Reality, calibration, structure and living worlds";
    const TOPIC_8: &str = "Estimation and gradients through contact";
    const TOPIC_9: &str = "Robot models and scene assets";

    const TOPICS: [&str; 9] = [
        TOPIC_1, TOPIC_2, TOPIC_3, TOPIC_4, TOPIC_5, TOPIC_6, TOPIC_7, TOPIC_8, TOPIC_9,
    ];

    /// Frozen verbatim URL list from `NAB-13` (98 URLs: 7, 25, 10, 13, 8, 14, 12, 4, 5).
    const FROZEN_URLS: &[(&str, &str)] = &[
        // Topic 1 (7)
        (TOPIC_1, "https://arxiv.org/pdf/2109.11978"),
        (TOPIC_1, "https://arxiv.org/html/2409.15610v1"),
        (TOPIC_1, "https://arxiv.org/html/2511.19204v3"),
        (TOPIC_1, "https://ar5iv.labs.arxiv.org/html/2212.00541"),
        (TOPIC_1, "https://arxiv.org/html/2409.10469v1"),
        (TOPIC_1, "https://arxiv.org/abs/2610.14064"),
        (TOPIC_1, "https://arxiv.org/abs/1803.07055"),
        // Topic 2 (25)
        (TOPIC_2, "https://arxiv.org/html/2409.06366v4"),
        (TOPIC_2, "https://arxiv.org/abs/2610.07597"),
        (TOPIC_2, "https://arxiv.org/html/2508.03660"),
        (TOPIC_2, "https://ar5iv.labs.arxiv.org/html/2203.11931"),
        (TOPIC_2, "https://arxiv.org/html/2505.05753v2"),
        (TOPIC_2, "https://arxiv.org/html/2509.23745v1"),
        (TOPIC_2, "https://arxiv.org/html/2602.05791v3"),
        (TOPIC_2, "https://arxiv.org/abs/2507.22653v2"),
        (TOPIC_2, "https://ar5iv.labs.arxiv.org/html/2207.11773"),
        (TOPIC_2, "https://arxiv.org/html/2512.00971"),
        (TOPIC_2, "https://www.arxiv.org/abs/2510.08768"),
        (
            TOPIC_2,
            "https://pmc.ncbi.nlm.nih.gov/articles/PMC11338828/",
        ),
        (TOPIC_2, "https://arxiv.org/html/2604.15854"),
        (TOPIC_2, "https://arxiv.org/html/2309.13099"),
        (TOPIC_2, "https://arxiv.org/html/2608.23100"),
        (TOPIC_2, "https://arxiv.org/html/2606.00702"),
        (TOPIC_2, "https://arxiv.org/abs/2502.10862"),
        (TOPIC_2, "https://ar5iv.labs.arxiv.org/html/2003.04276"),
        (TOPIC_2, "https://arxiv.org/html/2503.05696v4"),
        (TOPIC_2, "https://arxiv.org/abs/2210.02750"),
        (TOPIC_2, "https://arxiv.org/html/2505.21665"),
        (TOPIC_2, "https://arxiv.org/abs/2606.07424"),
        (TOPIC_2, "https://arxiv.org/html/2411.16206v2"),
        (TOPIC_2, "https://arxiv.org/abs/2310.15418"),
        (TOPIC_2, "https://arxiv.org/html/2410.10674v1"),
        // Topic 3 (10)
        (TOPIC_3, "https://arxiv.org/abs/2402.15552"),
        (TOPIC_3, "https://www.doi.org/10.1038/44416"),
        (TOPIC_3, "https://arxiv.org/html/2507.05695v4"),
        (TOPIC_3, "https://ar5iv.labs.arxiv.org/html/2010.01856"),
        (TOPIC_3, "https://ar5iv.labs.arxiv.org/html/2408.06316"),
        (TOPIC_3, "https://ar5iv.labs.arxiv.org/html/2305.18951"),
        (TOPIC_3, "https://arxiv.org/html/2410.23179v2"),
        (TOPIC_3, "https://arxiv.org/html/2403.17320"),
        (TOPIC_3, "https://arxiv.org/abs/2305.18415"),
        (TOPIC_3, "https://arxiv.org/html/2512.00727v1"),
        // Topic 4 (13)
        (TOPIC_4, "https://arxiv.org/pdf/1807.06614"),
        (TOPIC_4, "https://arxiv.org/pdf/1909.08124"),
        (TOPIC_4, "https://arxiv.org/pdf/2410.09512"),
        (TOPIC_4, "https://arxiv.org/pdf/1809.07279"),
        (TOPIC_4, "https://arxiv.org/pdf/1909.08560"),
        (
            TOPIC_4,
            "https://groups.csail.mit.edu/robotics-center/public_papers/Majumdar14a.pdf",
        ),
        (TOPIC_4, "https://arxiv.org/pdf/1010.2247"),
        (TOPIC_4, "https://arxiv.org/pdf/1601.04037"),
        (TOPIC_4, "https://arxiv.org/pdf/2404.07956"),
        (TOPIC_4, "https://arxiv.org/pdf/2006.09921"),
        (TOPIC_4, "https://arxiv.org/pdf/1909.09693"),
        (TOPIC_4, "https://arxiv.org/pdf/2011.00032"),
        (TOPIC_4, "https://arxiv.org/pdf/2109.09047"),
        // Topic 5 (8)
        (TOPIC_5, "https://arxiv.org/abs/1512.08055"),
        (TOPIC_5, "https://arxiv.org/pdf/1512.08055"),
        (TOPIC_5, "https://arxiv.org/pdf/2011.10756"),
        (TOPIC_5, "https://arxiv.org/pdf/2103.04660"),
        (
            TOPIC_5,
            "https://la.disneyresearch.com/wp-content/uploads/Joint-Optimization-of-Robot-Design-and-Motion-Parameters-using-the-Implicit-Function-Theorem-Paper.pdf",
        ),
        (TOPIC_5, "https://arxiv.org/pdf/0705.1284"),
        (
            TOPIC_5,
            "https://ptolemy.berkeley.edu/projects/robotics/~ronf/PAPERS/mplecnik-idetc16.pdf",
        ),
        (TOPIC_5, "https://arxiv.org/abs/math/9803150"),
        // Topic 6 (14)
        (TOPIC_6, "https://arxiv.org/html/2405.15771v2"),
        (TOPIC_6, "https://ar5iv.labs.arxiv.org/html/2008.10581"),
        (TOPIC_6, "https://arxiv.org/abs/1811.00145"),
        (TOPIC_6, "https://arxiv.org/pdf/2003.07739"),
        (TOPIC_6, "https://arxiv.org/abs/1505.02674"),
        (TOPIC_6, "https://ar5iv.arxiv.org/html/2204.04483"),
        (TOPIC_6, "https://arxiv.org/html/2312.04528v2"),
        (TOPIC_6, "https://ar5iv.arxiv.org/html/2201.09863"),
        (TOPIC_6, "https://ar5iv.labs.arxiv.org/html/2302.14545"),
        (TOPIC_6, "https://arxiv.org/abs/2510.00225"),
        (TOPIC_6, "https://ar5iv.labs.arxiv.org/html/2110.00339"),
        (TOPIC_6, "https://ar5iv.labs.arxiv.org/html/2111.12679"),
        (TOPIC_6, "https://ar5iv.labs.arxiv.org/html/2305.07766"),
        (TOPIC_6, "https://arxiv.org/abs/2607.00442"),
        // Topic 7 (12)
        (TOPIC_7, "https://arxiv.org/abs/2604.10351"),
        (TOPIC_7, "https://arxiv.org/abs/2503.01255"),
        (TOPIC_7, "https://arxiv.org/abs/2508.02194"),
        (TOPIC_7, "https://arxiv.org/abs/2509.06342"),
        (TOPIC_7, "https://arxiv.org/abs/2107.07511"),
        (TOPIC_7, "https://arxiv.org/html/2107.07511v6"),
        (TOPIC_7, "https://arxiv.org/abs/2510.04354"),
        (TOPIC_7, "https://suresim-robot-eval.github.io"),
        (TOPIC_7, "https://arxiv.org/abs/2202.13415"),
        (TOPIC_7, "https://arxiv.org/html/2606.26643v1"),
        (TOPIC_7, "https://www.atlantis-press.com/article/15203.pdf"),
        (TOPIC_7, "https://arxiv.org/abs/2509.19105"),
        // Topic 8 (4)
        (TOPIC_8, "https://arxiv.org/abs/1410.1465"),
        (TOPIC_8, "https://arxiv.org/abs/2010.14666"),
        (TOPIC_8, "https://arxiv.org/abs/2202.00817"),
        (TOPIC_8, "https://arxiv.org/abs/2109.05143"),
        // Topic 9 (5)
        (
            TOPIC_9,
            "https://github.com/google-deepmind/mujoco_menagerie",
        ),
        (TOPIC_9, "https://github.com/princeton-vl/infinigen"),
        (TOPIC_9, "https://github.com/robocasa/robocasa"),
        (TOPIC_9, "https://huggingface.co/datasets/hssd/hssd-hab"),
        (TOPIC_9, "https://aihabitat.org/datasets/hm3d/"),
    ];

    /// Four bare arXiv identifiers printed in `NAB-13` (derived to `https://arxiv.org/abs/<id>`).
    const FROZEN_DERIVED_ARXIV_IDS: &[(&str, &str)] = &[
        (TOPIC_1, "2510.25850"),
        (TOPIC_2, "2611.02462"),
        (TOPIC_6, "2603.13616"),
        (TOPIC_6, "2503.10966"),
    ];

    /// Single scheme-less address printed in `NAB-13` (derived by prefixing `https://`).
    const FROZEN_DERIVED_SCHEMELESS: (&str, &str) = (
        TOPIC_1,
        "raw.githubusercontent.com/LeCAR-Lab/dial-mpc/main/dial_mpc/examples/",
    );

    /// Five asset collections in topic 9 whose licences remain unverified at plan time.
    const ASSET_COLLECTIONS: &[&str] = &[
        "https://github.com/google-deepmind/mujoco_menagerie",
        "https://github.com/princeton-vl/infinigen",
        "https://github.com/robocasa/robocasa",
        "https://huggingface.co/datasets/hssd/hssd-hab",
        "https://aihabitat.org/datasets/hm3d/",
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

    fn load_frozen_tsv(rel_path: &str) -> Vec<FrozenMarkRow> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel_path);
        let text = fs::read_to_string(&path).expect("frozen marks TSV must be readable");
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

    fn load_frozen_marks() -> Vec<FrozenMarkRow> {
        load_frozen_tsv("tests/fixtures/sources/public_research_marks.tsv")
    }

    fn topic_sources(reg: &SourceRegister) -> Vec<&SourceRecord> {
        reg.sources
            .iter()
            .filter(|s| TOPICS.contains(&s.topic.as_str()))
            .collect()
    }

    fn find_by_locator<'a>(reg: &'a SourceRegister, locator: &str) -> &'a SourceRecord {
        topic_sources(reg)
            .into_iter()
            .find(|s| s.locator == locator)
            .expect("expected NAB-13 source locator in register")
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
        let verbatim_allowed: BTreeSet<&str> = FROZEN_URLS.iter().map(|(_, u)| *u).collect();
        let mut derived_allowed: BTreeSet<String> = FROZEN_DERIVED_ARXIV_IDS
            .iter()
            .map(|(_, id)| format!("https://arxiv.org/abs/{id}"))
            .collect();
        derived_allowed.insert(format!("https://{}", FROZEN_DERIVED_SCHEMELESS.1));

        for src in topic_sources(reg) {
            if src.unlocated {
                if !src.locator.is_empty() {
                    return Err(format!(
                        "unlocated source `{}` must have empty locator, got `{}`",
                        src.id, src.locator
                    ));
                }
                continue;
            }
            if src.locator_derived {
                if !derived_allowed.contains(src.locator.as_str()) {
                    return Err(format!(
                        "source `{}` has derived locator `{}` not built from NAB-13 text",
                        src.id, src.locator
                    ));
                }
            } else if !verbatim_allowed.contains(src.locator.as_str()) {
                return Err(format!(
                    "source `{}` has fabricated or unrecognized URL `{}`",
                    src.id, src.locator
                ));
            }
        }
        Ok(())
    }

    /// Resolve a fragment citation (e.g., `#minutes-and-dollars`) against a versioned source
    /// record, optionally constrained to `requested_version`. Fails if zero or multiple readings
    /// match, or if the matched reading's `version` does not equal `requested_version`.
    fn resolve_versioned_citation<'a>(
        src: &'a SourceRecord,
        fragment: &str,
        requested_version: Option<&str>,
    ) -> Result<&'a Reading, String> {
        let bare = fragment.trim().trim_start_matches('#').to_lowercase();
        let spaced = bare.replace('-', " ");
        let matches: Vec<&Reading> = src
            .readings
            .iter()
            .filter(|r| {
                let c = r.covers.to_lowercase();
                c.contains(&bare) || c.contains(&spaced)
            })
            .collect();
        if matches.is_empty() {
            return Err(format!(
                "source `{}` has no reading matching `{fragment}`",
                src.id
            ));
        }
        if matches.len() > 1 {
            return Err(format!(
                "source `{}` has ambiguous readings ({}) matching `{fragment}`",
                src.id,
                matches.len()
            ));
        }
        let reading = matches[0];
        if reading.version.trim().is_empty() {
            return Err(format!(
                "source `{}` reading for `{fragment}` is missing explicit version",
                src.id
            ));
        }
        if let Some(req) = requested_version
            && reading.version != req
        {
            return Err(format!(
                "source `{}` citation `{fragment}` lives in version `{}`, not requested version `{req}`",
                src.id, reading.version
            ));
        }
        Ok(reading)
    }

    #[test]
    fn ninety_eight_urls() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);

        let mut actual_urls: BTreeSet<String> = BTreeSet::new();
        for s in &srcs {
            assert_eq!(s.kind, SourceKind::Public, "{} must have kind=public", s.id);
            assert!(
                is_src_pub_nnn(&s.id),
                "{} must match SRC-PUB-nnn format",
                s.id
            );
            assert_eq!(
                s.read_on, "2026-11-21",
                "{} must have read_on=2026-11-21",
                s.id
            );
            if !s.locator_derived && !s.unlocated {
                assert!(
                    !s.locator.is_empty(),
                    "{} is neither derived nor unlocated so locator must be non-empty",
                    s.id
                );
                assert!(
                    actual_urls.insert(s.locator.clone()),
                    "duplicate verbatim URL `{}` on {}",
                    s.locator,
                    s.id
                );
            }
        }

        let frozen_set: BTreeSet<String> =
            FROZEN_URLS.iter().map(|(_, u)| (*u).to_owned()).collect();
        assert_eq!(frozen_set.len(), 98);
        assert_eq!(actual_urls.len(), 98);
        assert_eq!(actual_urls, frozen_set);
    }

    #[test]
    fn record_count_is_106() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);
        assert_eq!(srcs.len(), 106, "nine NAB-13 topics must hold 106 records");

        let mut url_records = 0usize;
        let mut derived_arxiv = Vec::new();
        let mut derived_schemeless = Vec::new();
        let mut unlocated_records = Vec::new();

        for s in &srcs {
            match (s.locator_derived, s.unlocated) {
                (false, false) => url_records += 1,
                (true, false) => {
                    if s.locator.starts_with("https://arxiv.org/abs/") {
                        derived_arxiv.push(s);
                    } else {
                        derived_schemeless.push(s);
                    }
                }
                (false, true) => {
                    assert!(
                        s.locator.is_empty(),
                        "unlocated {} must have empty locator",
                        s.id
                    );
                    unlocated_records.push(s);
                }
                (true, true) => {
                    assert!(
                        !(s.locator_derived && s.unlocated),
                        "{} cannot be both locator_derived and unlocated",
                        s.id
                    );
                }
            }
        }

        assert_eq!(url_records, 98, "98 verbatim URL records");
        assert_eq!(derived_arxiv.len(), 4, "4 derived arXiv records");
        assert_eq!(
            derived_schemeless.len(),
            1,
            "1 derived scheme-less dial-mpc record"
        );
        let dial_mpc = derived_schemeless[0];
        assert_eq!(
            dial_mpc.locator,
            format!("https://{}", FROZEN_DERIVED_SCHEMELESS.1)
        );
        assert_eq!(dial_mpc.topic, TOPIC_1);
        assert_eq!(dial_mpc.readings.len(), 1);
        assert_eq!(dial_mpc.readings[0].mark, ReadingMark::P);

        assert_eq!(unlocated_records.len(), 3, "3 unlocated records");
        let unlocated_titles: Vec<&str> =
            unlocated_records.iter().map(|r| r.title.as_str()).collect();
        assert!(
            unlocated_titles
                .iter()
                .any(|t| t.to_lowercase().contains("symmetry library") && t.contains("README")),
            "unlocated records must include a symmetry library's README"
        );
        assert!(unlocated_titles.iter().any(|t| t.contains("RoboBenchMart")));
        assert!(unlocated_titles.iter().any(|t| t.contains("MarketGen")));
    }

    #[test]
    fn per_topic_url_counts() {
        let reg = load_live_register();
        let srcs = topic_sources(&reg);

        let mut urls_by_topic: BTreeMap<&str, usize> = BTreeMap::new();
        for s in &srcs {
            if !s.locator_derived && !s.unlocated {
                *urls_by_topic.entry(s.topic.as_str()).or_insert(0) += 1;
            }
        }

        let expected: [(&str, usize); 9] = [
            (TOPIC_1, 7),
            (TOPIC_2, 25),
            (TOPIC_3, 10),
            (TOPIC_4, 13),
            (TOPIC_5, 8),
            (TOPIC_6, 14),
            (TOPIC_7, 12),
            (TOPIC_8, 4),
            (TOPIC_9, 5),
        ];
        for (topic, count) in expected {
            assert_eq!(
                urls_by_topic.get(topic).copied().unwrap_or(0),
                count,
                "URL count mismatch for topic `{topic}`"
            );
        }
        let sum: usize = urls_by_topic.values().sum();
        assert_eq!(sum, 98);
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
                    assert!(r.may_cite_without_reading && !r.reread_before_gate);
                } else {
                    assert!(!r.may_cite_without_reading && r.reread_before_gate);
                }
            }
        }

        assert_eq!(total_readings, 110);
        let expected_per_topic: [(&str, usize); 9] = [
            (TOPIC_1, 11),
            (TOPIC_2, 28),
            (TOPIC_3, 11),
            (TOPIC_4, 13),
            (TOPIC_5, 8),
            (TOPIC_6, 16),
            (TOPIC_7, 12),
            (TOPIC_8, 4),
            (TOPIC_9, 7),
        ];
        for (topic, expected_cnt) in expected_per_topic {
            assert_eq!(
                readings_by_topic.get(topic).copied().unwrap_or(0),
                expected_cnt,
                "reading count mismatch for topic `{topic}`"
            );
        }
        assert_eq!(reading_marks.get("P").copied().unwrap_or(0), 18);
        assert_eq!(reading_marks.get("F").copied().unwrap_or(0), 66);
        assert_eq!(reading_marks.get("S").copied().unwrap_or(0), 24);
        assert_eq!(reading_marks.get("U").copied().unwrap_or(0), 2);
        assert_eq!(reading_marks.get("R").copied().unwrap_or(0), 0);
        assert_eq!(reading_marks.get("M").copied().unwrap_or(0), 0);

        // Frozen plan-time bracket list: 102 brackets with 15 P, 63 F, 22 S, 2 U.
        let frozen = load_frozen_marks();
        assert_eq!(frozen.len(), 110, "frozen TSV must list all 110 readings");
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
                    .expect("known NAB-13 topic");
                seen_brackets.insert(row.bracket_id.clone(), (topic_static, row.bracket_mark));
            }
        }
        assert_eq!(seen_brackets.len(), 102);
        let mut bracket_marks: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, mark) in seen_brackets.values() {
            *bracket_marks.entry(mark.as_str()).or_insert(0) += 1;
        }
        assert_eq!(bracket_marks.get("P").copied().unwrap_or(0), 15);
        assert_eq!(bracket_marks.get("F").copied().unwrap_or(0), 63);
        assert_eq!(bracket_marks.get("S").copied().unwrap_or(0), 22);
        assert_eq!(bracket_marks.get("U").copied().unwrap_or(0), 2);

        // Combined NAB-12 + NAB-13 public register known answers:
        // 167 public records, 147 verbatim URLs, 163 brackets (39 P, 92 F, 30 S, 2 U),
        // 174 readings (43 P, 95 F, 34 S, 2 U), and 0 R or M readings.
        let all_public: Vec<&SourceRecord> = reg
            .sources
            .iter()
            .filter(|s| s.kind == SourceKind::Public)
            .collect();
        assert_eq!(all_public.len(), 167);
        let all_verbatim_urls = all_public
            .iter()
            .filter(|s| !s.locator_derived && !s.unlocated)
            .count();
        assert_eq!(all_verbatim_urls, 147);
        let mut all_pub_marks: BTreeMap<&str, usize> = BTreeMap::new();
        let mut all_pub_readings = 0usize;
        for s in &all_public {
            for r in &s.readings {
                all_pub_readings += 1;
                *all_pub_marks.entry(r.mark.as_str()).or_insert(0) += 1;
            }
        }
        assert_eq!(all_pub_readings, 174);
        assert_eq!(all_pub_marks.get("P").copied().unwrap_or(0), 43);
        assert_eq!(all_pub_marks.get("F").copied().unwrap_or(0), 95);
        assert_eq!(all_pub_marks.get("S").copied().unwrap_or(0), 34);
        assert_eq!(all_pub_marks.get("U").copied().unwrap_or(0), 2);
        assert_eq!(all_pub_marks.get("R").copied().unwrap_or(0), 0);
        assert_eq!(all_pub_marks.get("M").copied().unwrap_or(0), 0);

        let engines_frozen = load_frozen_tsv("tests/fixtures/sources/public_engines_marks.tsv");
        let mut combined_brackets: BTreeMap<String, ReadingMark> = BTreeMap::new();
        for row in engines_frozen.iter().chain(frozen.iter()) {
            combined_brackets
                .entry(row.bracket_id.clone())
                .or_insert(row.bracket_mark);
        }
        assert_eq!(combined_brackets.len(), 163);
        let mut cb_marks: BTreeMap<&str, usize> = BTreeMap::new();
        for m in combined_brackets.values() {
            *cb_marks.entry(m.as_str()).or_insert(0) += 1;
        }
        assert_eq!(cb_marks.get("P").copied().unwrap_or(0), 39);
        assert_eq!(cb_marks.get("F").copied().unwrap_or(0), 92);
        assert_eq!(cb_marks.get("S").copied().unwrap_or(0), 30);
        assert_eq!(cb_marks.get("U").copied().unwrap_or(0), 2);
    }

    #[test]
    fn shared_bracket_copies() {
        let reg = load_live_register();

        // 1. abs and pdf records of 1512.08055 each hold one F reading.
        let abs_1512 = find_by_locator(&reg, "https://arxiv.org/abs/1512.08055");
        let pdf_1512 = find_by_locator(&reg, "https://arxiv.org/pdf/1512.08055");
        assert_ne!(abs_1512.id, pdf_1512.id);
        assert_eq!(abs_1512.readings.len(), 1);
        assert_eq!(pdf_1512.readings.len(), 1);
        assert_eq!(abs_1512.readings[0].mark, ReadingMark::F);
        assert_eq!(pdf_1512.readings[0].mark, ReadingMark::F);

        // 2. abs and html records of 2107.07511 each hold one S reading.
        let abs_2107 = find_by_locator(&reg, "https://arxiv.org/abs/2107.07511");
        let html_2107 = find_by_locator(&reg, "https://arxiv.org/html/2107.07511v6");
        assert_ne!(abs_2107.id, html_2107.id);
        assert_eq!(abs_2107.readings.len(), 1);
        assert_eq!(html_2107.readings.len(), 1);
        assert_eq!(abs_2107.readings[0].mark, ReadingMark::S);
        assert_eq!(html_2107.readings[0].mark, ReadingMark::S);

        // 3. bare arXiv 2603.13616 and 2503.10966 each hold one P reading (derived locators).
        let seq_a = find_by_locator(&reg, "https://arxiv.org/abs/2603.13616");
        let seq_b = find_by_locator(&reg, "https://arxiv.org/abs/2503.10966");
        assert!(seq_a.locator_derived && seq_b.locator_derived);
        assert_eq!(seq_a.readings.len(), 1);
        assert_eq!(seq_b.readings.len(), 1);
        assert_eq!(seq_a.readings[0].mark, ReadingMark::P);
        assert_eq!(seq_b.readings[0].mark, ReadingMark::P);

        // 4. RoboBenchMart and MarketGen are two unlocated records, each with one P reading covering "abstract".
        let srcs = topic_sources(&reg);
        let rbm = srcs
            .iter()
            .find(|s| s.title.contains("RoboBenchMart"))
            .expect("RoboBenchMart record");
        let mg = srcs
            .iter()
            .find(|s| s.title.contains("MarketGen"))
            .expect("MarketGen record");
        assert_ne!(rbm.id, mg.id);
        assert!(rbm.unlocated && rbm.locator.is_empty());
        assert!(mg.unlocated && mg.locator.is_empty());
        assert_eq!(rbm.readings.len(), 1);
        assert_eq!(mg.readings.len(), 1);
        assert_eq!(rbm.readings[0].mark, ReadingMark::P);
        assert_eq!(mg.readings[0].mark, ReadingMark::P);
        assert_eq!(rbm.readings[0].covers, "abstract");
        assert_eq!(mg.readings[0].covers, "abstract");
    }

    #[test]
    fn u_sources_are_two() {
        let reg = load_live_register();
        let u_locators: BTreeSet<&str> = topic_sources(&reg)
            .into_iter()
            .filter(|s| s.readings.iter().any(|r| r.mark == ReadingMark::U))
            .map(|s| s.locator.as_str())
            .collect();
        let expected: BTreeSet<&str> = [
            "https://arxiv.org/abs/2610.14064",
            "https://arxiv.org/abs/2202.13415",
        ]
        .into_iter()
        .collect();
        assert_eq!(u_locators.len(), 2);
        assert_eq!(u_locators, expected);
    }

    #[test]
    fn u_source_is_never_citable() {
        let reg = load_live_register();
        for locator in [
            "https://arxiv.org/abs/2610.14064",
            "https://arxiv.org/abs/2202.13415",
        ] {
            let src = find_by_locator(&reg, locator);
            assert_eq!(src.weakest_mark, EffectiveMark::U);
            assert_eq!(src.readings.len(), 1);
            let r = &src.readings[0];
            assert_eq!(r.mark, ReadingMark::U);
            assert_eq!(r.effective_mark, EffectiveMark::U);
            assert!(
                !r.may_cite_without_reading,
                "U source `{}` must have may_cite_without_reading=false",
                src.id
            );
            assert!(
                r.reread_before_gate,
                "U source `{}` must have reread_before_gate=true",
                src.id
            );
        }
    }

    #[test]
    fn marks_match_frozen_list() {
        let reg = load_live_register();
        let frozen = load_frozen_marks();
        check_marks_match_frozen_list(&reg, &frozen)
            .expect("live NAB-13 marks must match frozen plan-time bracket list");

        // Negative control: raising a U source to S without a `reread` entry must fail.
        let u_src = find_by_locator(&reg, "https://arxiv.org/abs/2610.14064");
        let u_row = frozen
            .iter()
            .find(|r| r.source_id == u_src.id)
            .expect("frozen row for U source");
        let mutated_u_to_s = format!(
            r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "{id}"
kind = "public"
topic = "{topic}"
title = "arXiv 2610.14064"
locator = "https://arxiv.org/abs/2610.14064"
read_on = "2026-11-21"
licence = "n/a"

  [[source.reading]]
  mark = "S"
  covers = "silently upgraded from U to S without reread"
"#,
            id = u_src.id,
            topic = TOPIC_1
        );
        let parsed_bad = parse_str(&mutated_u_to_s, "u_to_s_bad.toml", &LoadOptions::default())
            .expect("mutated U->S TOML parses structurally");
        let err = check_marks_match_frozen_list(&parsed_bad, std::slice::from_ref(u_row))
            .expect_err("raising U to S without a reread entry must fail marks_match_frozen_list");
        assert!(
            err.contains("without a confirmed reread entry"),
            "unexpected error: {err}"
        );

        // Positive control: adding a confirmed reread entry with matching digest allows raising U -> P.
        let rr = RereadEntry {
            date: "2026-12-02".to_owned(),
            session: "session:nab13-test".to_owned(),
            at_version: "v1".to_owned(),
            result: RereadResult::Confirmed,
            note: "read primary text directly".to_owned(),
            record: "ledger:r-u-check".to_owned(),
        };
        let digest = reread_digest(&u_src.id, &rr);
        let upgraded_ok = format!(
            r#"{mutated_u_to_s}
  [[source.reread]]
  date = "2026-12-02"
  session = "session:nab13-test"
  at_version = "v1"
  result = "confirmed"
  note = "read primary text directly"
  record = "ledger:r-u-check"

[history]
reread_digests = ["{digest}"]
"#
        );
        let parsed_ok = parse_str(&upgraded_ok, "u_to_s_ok.toml", &LoadOptions::default())
            .expect("upgraded TOML with confirmed reread parses cleanly");
        check_marks_match_frozen_list(&parsed_ok, std::slice::from_ref(u_row))
            .expect("confirmed reread must allow raising mark above frozen U");
    }

    #[test]
    fn versioned_readings_do_not_merge() {
        let reg = load_live_register();
        let src = find_by_locator(&reg, "https://arxiv.org/abs/2510.25850");
        assert!(src.locator_derived);
        assert_eq!(
            src.readings.len(),
            2,
            "arXiv 2510.25850 must keep separate version 2 and version 3 readings"
        );

        let versions: BTreeSet<&str> = src.readings.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, BTreeSet::from(["2", "3"]));
        for r in &src.readings {
            assert_eq!(r.mark, ReadingMark::P);
        }

        // `#minutes-and-dollars` resolves uniquely to version 2.
        let r_dollars = resolve_versioned_citation(src, "#minutes-and-dollars", None)
            .expect("#minutes-and-dollars must resolve uniquely");
        assert_eq!(r_dollars.version, "2");
        let r_dollars_v2 = resolve_versioned_citation(src, "#minutes-and-dollars", Some("2"))
            .expect("#minutes-and-dollars must resolve against version 2");
        assert_eq!(r_dollars_v2.version, "2");

        // `#per-round-wall-clock` resolves uniquely to version 3.
        let r_wall = resolve_versioned_citation(src, "#per-round-wall-clock", Some("3"))
            .expect("#per-round-wall-clock must resolve against version 3");
        assert_eq!(r_wall.version, "3");

        // Negative control 1: citing `#minutes-and-dollars` against version 3 MUST fail.
        let err_v3 = resolve_versioned_citation(src, "#minutes-and-dollars", Some("3"))
            .expect_err("dollars figure cited against version 3 must fail");
        assert!(
            err_v3.contains("version `2`, not requested version `3`"),
            "unexpected error: {err_v3}"
        );

        // Negative control 2: merging both claims onto one reading without distinct versions fails.
        let merged = format!(
            r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-069"
kind = "public"
topic = "{TOPIC_1}"
title = "arXiv 2510.25850 merged"
locator = "https://arxiv.org/abs/2510.25850"
locator_derived = true
read_on = "2026-11-21"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  version = "3"
  covers = "per-round wall-clock and minutes-and-dollars figure merged into v3"
"#
        );
        let parsed = parse_str(&merged, "merged_v3.toml", &LoadOptions::default())
            .expect("merged fixture parses structurally");
        let bad_src = parsed.get("SRC-PUB-069").expect("SRC-PUB-069");
        let err_merged = resolve_versioned_citation(bad_src, "#minutes-and-dollars", Some("2"))
            .expect_err("merged v3 reading must not satisfy version 2 citation");
        assert!(err_merged.contains("version `3`, not requested version `2`"));
    }

    #[test]
    fn derived_ratio() {
        let reg = load_live_register();

        // Verify 1/(1 - 0.674) = 3.06748... stored as 3.07 with how = "derived" on arXiv 2606.07424.
        let src_share = find_by_locator(&reg, "https://arxiv.org/abs/2606.07424");
        assert_eq!(src_share.readings.len(), 1);
        assert_eq!(src_share.readings[0].mark, ReadingMark::P);
        let figs = &src_share.readings[0].figures;
        let raw_pct = figs
            .iter()
            .find(|f| f.value == "67.4")
            .expect("67.4% raw-text figure on arXiv 2606.07424");
        assert_eq!(raw_pct.how, FigureHow::RawText);
        assert_eq!(raw_pct.unit, "%");

        let ratio_fig = figs
            .iter()
            .find(|f| f.value == "3.07")
            .expect("3.07 derived ratio figure on arXiv 2606.07424");
        assert_eq!(ratio_fig.how, FigureHow::Derived);
        let pct_val: f64 = raw_pct.value.parse().expect("67.4 parses as f64");
        let computed = 1.0 / (1.0 - pct_val / 100.0);
        assert!(
            (computed - 3.067_484_662_576_687).abs() < 1e-12,
            "1/(1 - 0.674) must equal 3.06748..., got {computed}"
        );
        assert_eq!(format!("{computed:.2}"), ratio_fig.value);

        // Verify the remaining six table rows are all typed figures on their exact sources.
        let src_cluster = find_by_locator(&reg, "https://arxiv.org/html/2505.21665");
        assert_eq!(src_cluster.readings[0].mark, ReadingMark::P);
        assert!(
            src_cluster.readings[0]
                .figures
                .iter()
                .any(|f| f.value.contains("780"))
        );
        assert!(
            src_cluster.readings[0]
                .figures
                .iter()
                .any(|f| f.value == "78")
        );

        let src_acc = find_by_locator(&reg, "https://ar5iv.labs.arxiv.org/html/2305.07766");
        assert_eq!(src_acc.readings[0].mark, ReadingMark::S);
        assert!(
            src_acc.readings[0]
                .figures
                .iter()
                .any(|f| f.value == "77.7" && f.unit.contains("300"))
        );

        let src_abs = find_by_locator(&reg, "https://arxiv.org/abs/2604.10351");
        assert_eq!(src_abs.readings[0].mark, ReadingMark::P);
        assert!(
            src_abs.readings[0]
                .figures
                .iter()
                .any(|f| f.value.contains("46%") && f.value.contains("75%"))
        );

        // Three "as in the paper" rows leave `value` empty (`""`) for the first re-read to fill.
        for (locator, expected_fig_name) in [
            (
                "https://arxiv.org/html/2409.06366v4",
                "robot_and_step_counts",
            ),
            (
                "https://arxiv.org/html/2505.05753v2",
                "step_and_device_counts",
            ),
            (
                "https://arxiv.org/html/2511.19204v3",
                "hardware_and_sample_counts",
            ),
        ] {
            let s = find_by_locator(&reg, locator);
            let p_reading = s
                .readings
                .iter()
                .find(|r| r.mark == ReadingMark::P)
                .expect("split source must have a P reading");
            let fig = p_reading
                .figures
                .iter()
                .find(|f| f.name == expected_fig_name)
                .expect("typed figure row must exist on P reading");
            assert_eq!(
                fig.value, "",
                "{locator} figure `{expected_fig_name}` must leave value empty for first re-read"
            );
            assert_eq!(fig.how, FigureHow::RawText);
        }
    }

    #[test]
    fn asset_licences_unverified() {
        let reg = load_live_register();
        let asset_set: BTreeSet<&str> = ASSET_COLLECTIONS.iter().copied().collect();
        let mut seen_assets: BTreeSet<&str> = BTreeSet::new();

        for s in topic_sources(&reg) {
            if asset_set.contains(s.locator.as_str()) {
                seen_assets.insert(s.locator.as_str());
                assert_eq!(s.topic, TOPIC_9);
                assert_eq!(
                    s.licence, "unknown",
                    "asset collection {} must carry licence=\"unknown\"",
                    s.id
                );
                assert!(
                    !s.licence_verified,
                    "asset collection {} must carry licence_verified=false",
                    s.id
                );
            } else {
                assert_eq!(
                    s.licence, "n/a",
                    "non-asset NAB-13 record {} must carry licence=\"n/a\"",
                    s.id
                );
            }
        }
        assert_eq!(seen_assets.len(), 5);
        assert_eq!(seen_assets, asset_set);
    }

    #[test]
    fn no_url_is_fabricated() {
        let reg = load_live_register();
        check_no_url_is_fabricated(&reg)
            .expect("every NAB-13 URL must appear verbatim or derive from NAB-13 text");

        // Negative control: a fabricated URL in a NAB-13 topic fails check_no_url_is_fabricated.
        let fabricated = format!(
            r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-999"
kind = "public"
topic = "{TOPIC_8}"
title = "Fabricated contact paper"
locator = "https://arxiv.org/abs/9999.99999"
read_on = "2026-11-21"
licence = "n/a"

  [[source.reading]]
  mark = "F"
  covers = "invented URL"
"#
        );
        let parsed = parse_str(
            &fabricated,
            "fabricated_nab13.toml",
            &LoadOptions::default(),
        )
        .expect("fabricated fixture parses structurally");
        let err = check_no_url_is_fabricated(&parsed)
            .expect_err("fabricated URL must fail no_url_is_fabricated");
        assert!(err.contains("fabricated or unrecognized URL"));
    }
}
