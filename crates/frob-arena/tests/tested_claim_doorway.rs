#![forbid(unsafe_code)]

//! Unit tests for `RC2-06`: closing the `Tested`-claim doorway hole in
//! `frob_arena::runner::issue_tested_scorecard_claim`.
//!
//! Covers:
//! - accept (every episode run again with the same result -> `EvidenceClass::Tested`);
//! - rows of a ledger alone -> at most `Estimated`; rows that running does not confirm -> `NotReproduced`;
//! - nothing is executed for a claim that is refused or capped anyway;
//! - wrong task -> `DoorwayRefusalCode::TaskMismatch`; the same episode twice -> `DuplicateEpisode`;
//! - missing run -> `DoorwayRefusalCode::MissingRun` naming the row;
//! - unfinished run -> `DoorwayRefusalCode::UnfinishedRun` naming the row;
//! - wrong design -> `DoorwayRefusalCode::DesignMismatch` naming the row;
//! - wrong controller -> `DoorwayRefusalCode::ControllerMismatch` naming the row;
//! - missing episode -> `DoorwayRefusalCode::MissingEpisode` naming the row;
//! - wrong trace digest -> `DoorwayRefusalCode::TraceDigestMismatch` naming the row;
//! - wrong verdict -> `DoorwayRefusalCode::VerdictMismatch` naming the row (negative-control target);
//! - synthetic / fixture runs capped at `EvidenceClass::Estimated` with `OriginSynthetic`;
//! - claim `InputRef` digest changes when episode order or content changes;
//! - empty scorecard and empty design/controller refused.

use std::collections::BTreeMap;

use frob_arena::VerdictKind;
use frob_arena::metrics::EpisodeOutcome;
use frob_arena::registry::SplitPartition;
use frob_arena::runner::{
    DoorwayRefusalCode, EpisodeExecutor, ExecutedEpisode, RecordedEpisode, RecordedScorecard,
    RunExecutionClass, RunId, RunSource, RunSourceError, RunStatus, StoredEpisodeRecord,
    StoredRunRecord, WorldAddress, issue_tested_scorecard_claim,
};
use frob_core::evidence::{ConditionFlag, DetClass, EvidenceClass, FlagSet, TierMeet};
use frob_core::id::{Blake3, hash_blob};

#[derive(Default)]
struct MemoryRunSource {
    runs: BTreeMap<String, StoredRunRecord>,
    episodes: BTreeMap<(String, WorldAddress), StoredEpisodeRecord>,
}

impl MemoryRunSource {
    fn insert_run(&mut self, rec: StoredRunRecord) {
        self.runs.insert(rec.run.as_str().to_owned(), rec);
    }

    fn insert_episode(&mut self, run: &RunId, ep: StoredEpisodeRecord) {
        self.episodes
            .insert((run.as_str().to_owned(), ep.world), ep);
    }
}

impl RunSource for MemoryRunSource {
    fn lookup_run(&self, run: &RunId) -> Result<Option<StoredRunRecord>, RunSourceError> {
        Ok(self.runs.get(run.as_str()).cloned())
    }

    fn lookup_episode(
        &self,
        run: &RunId,
        world: WorldAddress,
    ) -> Result<Option<StoredEpisodeRecord>, RunSourceError> {
        Ok(self
            .episodes
            .get(&(run.as_str().to_owned(), world))
            .cloned())
    }
}

/// Something small that these tests can really run: a register that is stepped 100 times. World 2 is infeasible.
#[derive(Default)]
struct Machine {
    executed: Vec<WorldAddress>,
    breaks_in: Option<u32>,
}

impl Machine {
    fn run(world: WorldAddress) -> ExecutedEpisode {
        let mut state = world.run_seed ^ (u64::from(world.world) << 32);
        let mut trace = Vec::new();
        for _ in 0..100 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            trace.extend_from_slice(&state.to_le_bytes());
        }
        ExecutedEpisode {
            trace_digest: hash_blob(&trace),
            verdict: if world.world == 2 {
                VerdictKind::Infeasible
            } else {
                VerdictKind::Pass
            },
        }
    }
}

impl EpisodeExecutor for Machine {
    fn execute(
        &mut self,
        _: &RunId,
        world: WorldAddress,
    ) -> Result<ExecutedEpisode, RunSourceError> {
        if self.breaks_in == Some(world.world) {
            return Err(RunSourceError::new("the machine stopped"));
        }
        self.executed.push(world);
        Ok(Self::run(world))
    }
}

fn outcome(verdict: VerdictKind) -> EpisodeOutcome {
    EpisodeOutcome {
        verdict,
        margin: match verdict {
            VerdictKind::Pass => Some(1.5),
            VerdictKind::Fail => Some(-0.5),
            VerdictKind::Infeasible => None,
        },
        time_to_verdict_s: 0.25,
        censored: false,
    }
}

fn digest_of(tag: &str) -> Blake3 {
    hash_blob(tag.as_bytes())
}

fn fixture_setup(exec_class: RunExecutionClass) -> (MemoryRunSource, RecordedScorecard, RunId) {
    let run = RunId::new("r:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        .expect("run id");
    let mut src = MemoryRunSource::default();
    src.insert_run(StoredRunRecord {
        run: run.clone(),
        status: RunStatus::Completed,
        design_id: "threshold-cart-60".to_owned(),
        controller_id: "c:cart-pd-v1".to_owned(),
        task: "lip-12mm-high-load".to_owned(),
        execution_class: exec_class,
    });

    let mut episodes = Vec::new();
    for world in 0..3 {
        let world = WorldAddress::recorded(7, world, 0);
        let ExecutedEpisode {
            trace_digest: td,
            verdict,
        } = Machine::run(world);
        src.insert_episode(
            &run,
            StoredEpisodeRecord {
                world,
                trace_digest: td,
                verdict,
            },
        );
        episodes.push(RecordedEpisode {
            run: run.clone(),
            world,
            trace_digest: td,
            outcome: outcome(verdict),
        });
    }

    let card = RecordedScorecard::build(
        "m1-threshold-cart-60-vs-75",
        "threshold-cart-60",
        "c:cart-pd-v1",
        &[(
            "lip-12mm-high-load",
            SplitPartition::ConfirmHeldOut,
            &episodes,
        )],
        false,
    );
    (src, card, run)
}

#[test]
fn accept_verified_referee_runs_mints_tested_claim() {
    let (src, card, _) = fixture_setup(RunExecutionClass::Referee);
    let mut machine = Machine::default();
    let issued = issue_tested_scorecard_claim(
        card,
        &src,
        Some(&mut machine),
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("episodes that run again with the same result must mint a Tested claim");

    assert_eq!(issued.claim.class(), EvidenceClass::Tested);
    let worlds: Vec<u32> = machine.executed.iter().map(|w| w.world).collect();
    assert_eq!(worlds, [0, 1, 2], "every episode is run once");
    assert!(
        !issued
            .claim
            .conditions()
            .contains(ConditionFlag::OriginSynthetic)
    );
    assert_eq!(issued.scorecard.total_episodes, 3);
    assert_eq!(issued.scorecard.total_passed, 2);
    assert_eq!(issued.scorecard.total_infeasible, 1);
    assert!(
        !issued
            .scorecard
            .authorization
            .execution_authorized
            .as_bool()
    );
}

#[test]
fn rows_alone_never_give_tested() {
    let (src, card, _) = fixture_setup(RunExecutionClass::Referee);
    let issued = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("rows that agree still give a claim");
    assert_eq!(
        issued.claim.class(),
        EvidenceClass::Estimated,
        "nothing was run (and fails under the rc2-06-trust-ledger negative control)"
    );
}

/// Whoever invents a run writes ledger and scorecard alike, so only running it tells.
#[test]
fn invented_rows_are_refused_by_running_them_and_name_the_row() {
    for invent_verdict in [false, true] {
        let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
        let mut episodes = card.tasks()[0].episodes.clone();
        if invent_verdict {
            episodes[2].outcome = outcome(VerdictKind::Pass);
        } else {
            episodes[2].trace_digest = digest_of("referee-state:2");
        }
        let RecordedEpisode {
            world,
            trace_digest,
            outcome,
            ..
        } = episodes[2];
        let verdict = outcome.verdict;
        src.insert_episode(
            &run,
            StoredEpisodeRecord {
                world,
                trace_digest,
                verdict,
            },
        );
        let card = RecordedScorecard::build(
            "invented",
            "threshold-cart-60",
            "c:cart-pd-v1",
            &[(
                "lip-12mm-high-load",
                SplitPartition::ConfirmHeldOut,
                &episodes,
            )],
            false,
        );
        let err = issue_tested_scorecard_claim(
            card,
            &src,
            Some(&mut Machine::default()),
            TierMeet::Referee,
            DetClass::D1CrossBackend,
            FlagSet::new(),
        )
        .expect_err("a row that running does not confirm must refuse");
        assert_eq!(err.code, DoorwayRefusalCode::NotReproduced);
        assert_eq!(err.task_name, "lip-12mm-high-load");
        assert_eq!(err.row_index, 2);
        assert_eq!(err.world, Some(world));
    }
}

#[test]
fn an_episode_that_cannot_be_run_is_refused_and_names_row() {
    let (src, card, _) = fixture_setup(RunExecutionClass::Referee);
    let mut machine = Machine {
        breaks_in: Some(1),
        ..Machine::default()
    };
    let err = issue_tested_scorecard_claim(
        card,
        &src,
        Some(&mut machine),
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("an episode that did not run confirms nothing");
    assert_eq!(err.code, DoorwayRefusalCode::ExecutionFailed);
    assert_eq!(err.row_index, 1);
    assert!(err.detail.contains("the machine stopped"));
}

#[test]
fn nothing_is_run_for_a_claim_that_is_capped_or_refused() {
    for class in [RunExecutionClass::Synthetic, RunExecutionClass::Fixture] {
        let (src, card, _) = fixture_setup(class);
        let mut machine = Machine::default();
        let issued = issue_tested_scorecard_claim(
            card,
            &src,
            Some(&mut machine),
            TierMeet::Referee,
            DetClass::D0Exact,
            FlagSet::new(),
        )
        .expect("a capped claim");
        assert_eq!(issued.claim.class(), EvidenceClass::Estimated);
        assert!(machine.executed.is_empty());
    }

    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    let last = WorldAddress::recorded(7, 2, 0);
    src.episodes.remove(&(run.as_str().to_owned(), last));
    let mut machine = Machine::default();
    let err = issue_tested_scorecard_claim(
        card,
        &src,
        Some(&mut machine),
        TierMeet::Referee,
        DetClass::D0Exact,
        FlagSet::new(),
    )
    .expect_err("the last row has no episode");
    assert_eq!(err.code, DoorwayRefusalCode::MissingEpisode);
    assert!(machine.executed.is_empty());
}

#[test]
fn wrong_task_is_refused_and_names_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    src.runs.get_mut(run.as_str()).expect("run").task = "flat-floor".to_owned();

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("a run of another task must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::TaskMismatch);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 0);
    assert!(err.detail.contains("flat-floor"));
}

#[test]
fn the_same_episode_counts_once() {
    let (src, card, run) = fixture_setup(RunExecutionClass::Referee);
    let once = card.tasks()[0].episodes.clone();
    let mut twice = once.clone();
    twice.push(once[1].clone());
    let split = SplitPartition::ConfirmHeldOut;
    let task = "lip-12mm-high-load";
    // Twice in one row of tasks, and once in each of two.
    for (tasks, row) in [
        (vec![(task, split, twice.as_slice())], 3),
        (
            vec![(task, split, once.as_slice()), (task, split, &once[1..2])],
            0,
        ),
    ] {
        let card =
            RecordedScorecard::build("twice", "threshold-cart-60", "c:cart-pd-v1", &tasks, false);
        let err = issue_tested_scorecard_claim(
            card,
            &src,
            None,
            TierMeet::Referee,
            DetClass::D1CrossBackend,
            FlagSet::new(),
        )
        .expect_err("the same episode twice must refuse");
        assert_eq!(err.code, DoorwayRefusalCode::DuplicateEpisode);
        assert_eq!(err.row_index, row);
        assert_eq!(err.run_id.as_deref(), Some(run.as_str()));
        assert_eq!(err.world, Some(WorldAddress::recorded(7, 1, 0)));
    }
}

#[test]
fn another_order_and_another_seed_are_no_duplicates() {
    let (mut src, card, _) = fixture_setup(RunExecutionClass::Referee);
    let mut episodes = card.tasks()[0].episodes.clone();
    episodes.reverse();
    let other = RunId::new("r:the-same-worlds-with-seed-8").expect("run id");
    src.insert_run(StoredRunRecord {
        run: other.clone(),
        status: RunStatus::Completed,
        design_id: "threshold-cart-60".to_owned(),
        controller_id: "c:cart-pd-v1".to_owned(),
        task: "lip-12mm-high-load".to_owned(),
        execution_class: RunExecutionClass::Referee,
    });
    for world in 0..3 {
        let world = WorldAddress::recorded(8, world, 0);
        let ExecutedEpisode {
            trace_digest,
            verdict,
        } = Machine::run(world);
        src.insert_episode(
            &other,
            StoredEpisodeRecord {
                world,
                trace_digest,
                verdict,
            },
        );
        episodes.push(RecordedEpisode {
            run: other.clone(),
            world,
            trace_digest,
            outcome: outcome(verdict),
        });
    }
    let card = RecordedScorecard::build(
        "two-seeds",
        "threshold-cart-60",
        "c:cart-pd-v1",
        &[(
            "lip-12mm-high-load",
            SplitPartition::ConfirmHeldOut,
            &episodes,
        )],
        false,
    );
    let issued = issue_tested_scorecard_claim(
        card,
        &src,
        Some(&mut Machine::default()),
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("six different episodes");
    assert_eq!(issued.claim.class(), EvidenceClass::Tested);
    assert_eq!(issued.scorecard.total_episodes, 6);
}

#[test]
fn missing_run_is_refused_and_names_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    src.runs.remove(run.as_str());

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("missing run must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::MissingRun);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 0);
    assert_eq!(err.run_id.as_deref(), Some(run.as_str()));
}

#[test]
fn unfinished_run_is_refused_and_names_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    src.runs.get_mut(run.as_str()).expect("run").status =
        RunStatus::Unfinished("cancelled".to_owned());

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("unfinished run must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::UnfinishedRun);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 0);
    assert!(err.detail.contains("cancelled"));
}

#[test]
fn wrong_design_is_refused_and_names_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    src.runs.get_mut(run.as_str()).expect("run").design_id = "threshold-cart-75".to_owned();

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("wrong design must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::DesignMismatch);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 0);
    assert!(err.detail.contains("threshold-cart-75"));
}

#[test]
fn wrong_controller_is_refused_and_names_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    src.runs.get_mut(run.as_str()).expect("run").controller_id = "c:other-controller".to_owned();

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("wrong controller must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::ControllerMismatch);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 0);
}

#[test]
fn wrong_trace_digest_is_refused_and_names_exact_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    let w1 = WorldAddress::recorded(7, 1, 0);
    src.episodes
        .get_mut(&(run.as_str().to_owned(), w1))
        .expect("ep 1")
        .trace_digest = digest_of("tampered-trace-w1");

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("wrong trace digest must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::TraceDigestMismatch);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 1);
    assert_eq!(err.world, Some(w1));
}

#[test]
fn wrong_verdict_is_refused_and_names_exact_row() {
    let (mut src, card, run) = fixture_setup(RunExecutionClass::Referee);
    let w2 = WorldAddress::recorded(7, 2, 0);
    src.episodes
        .get_mut(&(run.as_str().to_owned(), w2))
        .expect("ep 2")
        .verdict = VerdictKind::Fail;

    let err = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err(
        "wrong verdict must refuse (and fails under rc2-06-skip-verdict-check negative control)",
    );
    assert_eq!(err.code, DoorwayRefusalCode::VerdictMismatch);
    assert_eq!(err.task_name, "lip-12mm-high-load");
    assert_eq!(err.row_index, 2);
    assert_eq!(err.world, Some(w2));
}

#[test]
fn synthetic_and_fixture_runs_are_capped_at_estimated() {
    for class in [RunExecutionClass::Synthetic, RunExecutionClass::Fixture] {
        let (src, card, _) = fixture_setup(class);
        let issued = issue_tested_scorecard_claim(
            card,
            &src,
            None,
            TierMeet::Referee,
            DetClass::D0Exact,
            FlagSet::new(),
        )
        .expect("verified synthetic/fixture run still returns a claim, capped at Estimated");
        assert_eq!(
            issued.claim.class(),
            EvidenceClass::Estimated,
            "{class} run must never raise class above Estimated"
        );
        assert!(
            issued
                .claim
                .conditions()
                .contains(ConditionFlag::OriginSynthetic),
            "{class} run must stamp OriginSynthetic"
        );
    }
}

#[test]
fn mixed_referee_and_synthetic_runs_cap_whole_claim_at_estimated() {
    let run_real = RunId::new("r:real-referee-run").expect("run_real");
    let run_syn = RunId::new("r:synthetic-fixture-run").expect("run_syn");
    let mut src = MemoryRunSource::default();
    src.insert_run(StoredRunRecord {
        run: run_real.clone(),
        status: RunStatus::Completed,
        design_id: "d:cart".to_owned(),
        controller_id: "c:ctrl".to_owned(),
        task: "mixed-task".to_owned(),
        execution_class: RunExecutionClass::Referee,
    });
    src.insert_run(StoredRunRecord {
        run: run_syn.clone(),
        status: RunStatus::Completed,
        design_id: "d:cart".to_owned(),
        controller_id: "c:ctrl".to_owned(),
        task: "mixed-task".to_owned(),
        execution_class: RunExecutionClass::Synthetic,
    });
    let w0 = WorldAddress::recorded(1, 0, 0);
    let w1 = WorldAddress::recorded(1, 1, 0);
    let d0 = digest_of("real-ep0");
    let d1 = digest_of("syn-ep1");
    src.insert_episode(
        &run_real,
        StoredEpisodeRecord {
            world: w0,
            trace_digest: d0,
            verdict: VerdictKind::Pass,
        },
    );
    src.insert_episode(
        &run_syn,
        StoredEpisodeRecord {
            world: w1,
            trace_digest: d1,
            verdict: VerdictKind::Pass,
        },
    );

    let eps = [
        RecordedEpisode {
            run: run_real,
            world: w0,
            trace_digest: d0,
            outcome: outcome(VerdictKind::Pass),
        },
        RecordedEpisode {
            run: run_syn,
            world: w1,
            trace_digest: d1,
            outcome: outcome(VerdictKind::Pass),
        },
    ];
    let card = RecordedScorecard::build(
        "mixed-battery",
        "d:cart",
        "c:ctrl",
        &[("mixed-task", SplitPartition::ConfirmHeldOut, &eps)],
        false,
    );
    let issued = issue_tested_scorecard_claim(
        card,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("mixed battery accepted at Estimated");
    assert_eq!(issued.claim.class(), EvidenceClass::Estimated);
    assert!(
        issued
            .claim
            .conditions()
            .contains(ConditionFlag::OriginSynthetic)
    );
}

#[test]
fn digest_changes_when_episode_order_or_content_changes() {
    let run = RunId::new("r:order-sensitivity").expect("run");
    let mut src = MemoryRunSource::default();
    src.insert_run(StoredRunRecord {
        run: run.clone(),
        status: RunStatus::Completed,
        design_id: "d:cart".to_owned(),
        controller_id: "c:ctrl".to_owned(),
        task: "task".to_owned(),
        execution_class: RunExecutionClass::Referee,
    });
    let w0 = WorldAddress::recorded(1, 0, 0);
    let w1 = WorldAddress::recorded(1, 1, 0);
    let d0 = digest_of("trace-A");
    let d1 = digest_of("trace-B");
    let d1_alt = digest_of("trace-B-modified");

    src.insert_episode(
        &run,
        StoredEpisodeRecord {
            world: w0,
            trace_digest: d0,
            verdict: VerdictKind::Pass,
        },
    );
    src.insert_episode(
        &run,
        StoredEpisodeRecord {
            world: w1,
            trace_digest: d1,
            verdict: VerdictKind::Pass,
        },
    );

    let ep0 = RecordedEpisode {
        run: run.clone(),
        world: w0,
        trace_digest: d0,
        outcome: outcome(VerdictKind::Pass),
    };
    let ep1 = RecordedEpisode {
        run: run.clone(),
        world: w1,
        trace_digest: d1,
        outcome: outcome(VerdictKind::Pass),
    };

    let card_ab = RecordedScorecard::build(
        "order-test",
        "d:cart",
        "c:ctrl",
        &[(
            "task",
            SplitPartition::ConfirmHeldOut,
            &[ep0.clone(), ep1.clone()],
        )],
        false,
    );
    let card_ba = RecordedScorecard::build(
        "order-test",
        "d:cart",
        "c:ctrl",
        &[("task", SplitPartition::ConfirmHeldOut, &[ep1, ep0.clone()])],
        false,
    );

    let claim_ab = issue_tested_scorecard_claim(
        card_ab,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("ab");
    let claim_ba = issue_tested_scorecard_claim(
        card_ba,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("ba");
    assert_ne!(
        claim_ab.claim.weakest().digest,
        claim_ba.claim.weakest().digest,
        "reordering episodes must change the claim InputRef digest"
    );

    // Changing one episode's trace digest (in both ledger and scorecard) must also change the digest.
    src.insert_episode(
        &run,
        StoredEpisodeRecord {
            world: w1,
            trace_digest: d1_alt,
            verdict: VerdictKind::Pass,
        },
    );
    let ep1_alt = RecordedEpisode {
        run,
        world: w1,
        trace_digest: d1_alt,
        outcome: outcome(VerdictKind::Pass),
    };
    let card_alt = RecordedScorecard::build(
        "order-test",
        "d:cart",
        "c:ctrl",
        &[("task", SplitPartition::ConfirmHeldOut, &[ep0, ep1_alt])],
        false,
    );
    let claim_alt = issue_tested_scorecard_claim(
        card_alt,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect("alt");
    assert_ne!(
        claim_ab.claim.weakest().digest,
        claim_alt.claim.weakest().digest,
        "changing one episode's trace digest must change the claim InputRef digest"
    );
}

#[test]
fn empty_scorecard_is_refused() {
    let src = MemoryRunSource::default();
    let empty = RecordedScorecard::build("empty", "d:cart", "c:ctrl", &[], false);
    let err = issue_tested_scorecard_claim(
        empty,
        &src,
        None,
        TierMeet::Referee,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("empty scorecard must refuse");
    assert_eq!(err.code, DoorwayRefusalCode::EmptyScorecard);
}
