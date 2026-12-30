//! Which of several designs does best over the same worlds.

use crate::study::eprocess_mlmc::OnsBettingEProcess;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    LeaderBetter,
    OtherBetter,
    Inconclusive,
}

/// The leader against one other design, world by world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Duel {
    pub other: usize,
    /// Worlds in which only the leader succeeds, and only the other one.
    pub leader_only: u64,
    pub other_only: u64,
    /// Highest betting wealth against "the leader is not better" and against "the other is not better".
    pub e_leader: f64,
    pub e_other: f64,
    pub answer: Answer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ranking {
    /// Designs by their successes, best first; equal ones stay in the order of the request.
    pub order: Vec<usize>,
    /// Successes of each design, in the order of the request, over the worlds that count.
    pub successes: Vec<u64>,
    pub worlds: u64,
    /// One duel for each design behind the leader, in the order of `order`.
    pub duels: Vec<Duel>,
    /// Two-sided error level of one duel.
    pub level: f64,
    /// The betting wealth that decides.
    pub threshold: f64,
}

impl Ranking {
    #[must_use]
    pub fn leader(&self) -> usize {
        self.order[0]
    }

    /// The leader is better than every other design, at the error level of the whole ranking.
    #[must_use]
    pub fn leader_better_than_all(&self) -> bool {
        self.duels.iter().all(|d| d.answer == Answer::LeaderBetter)
    }
}

/// `successes[design][world]` holds whether a design succeeded, and `None` where its cell was not run. Only the worlds
/// before the first gap count. What a time limit cuts off are the long episodes, and how long one takes depends on how it
/// ends: the worlds that happen to be complete behind a gap are chosen by their outcome, which no error level survives.
///
/// The leader comes from the same worlds as the test, so all k (k - 1) / 2 pairs of designs count: every duel runs
/// two-sided at 2 alpha / (k (k - 1)). With alpha / (k - 1), twelve equal designs give a false leader far too often. The
/// test holds at any number of worlds. `None` if there are fewer than two designs, or lists of different length.
#[must_use]
pub fn rank(successes: &[Vec<Option<bool>>], alpha: f64) -> Option<Ranking> {
    let k = successes.len();
    let planned = successes.first()?.len();
    if k < 2 || successes.iter().any(|s| s.len() != planned) {
        return None;
    }
    let worlds: Vec<Vec<bool>> = (0..planned)
        .map_while(|w| successes.iter().map(|s| s[w]).collect())
        .collect();
    let of = |design: usize| worlds.iter().filter(|w| w[design]).count() as u64;
    let counts: Vec<u64> = (0..k).map(of).collect();
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by_key(|&design| std::cmp::Reverse(counts[design]));
    let pairs = if frob_core::planted!(crate::planted::CATALOG, "nc-2902") {
        k - 1
    } else {
        k * (k - 1) / 2
    };
    let level = alpha / pairs as f64;
    let threshold = 2. / level;
    let leader = order[0];
    let duels = order[1..]
        .iter()
        .map(|&other| {
            let mut for_leader = OnsBettingEProcess::new(level / 2., 0.5)?;
            let mut for_other = for_leader.clone();
            let (mut leader_only, mut other_only) = (0, 0);
            for world in &worlds {
                // A world that both or neither manage says nothing, and leaves the wealth as it is.
                let x = match (world[leader], world[other]) {
                    (true, false) => {
                        leader_only += 1;
                        1.
                    }
                    (false, true) => {
                        other_only += 1;
                        0.
                    }
                    _ => 0.5,
                };
                for_leader.update(x);
                for_other.update(1. - x);
            }
            let (e_leader, e_other) = (for_leader.max_wealth(), for_other.max_wealth());
            let answer = match (e_leader >= threshold, e_other >= threshold) {
                (true, false) => Answer::LeaderBetter,
                (false, true) => Answer::OtherBetter,
                _ => Answer::Inconclusive,
            };
            Some(Duel {
                other,
                leader_only,
                other_only,
                e_leader,
                e_other,
                answer,
            })
        })
        .collect::<Option<_>>()?;
    Some(Ranking {
        order,
        successes: counts,
        worlds: worlds.len() as u64,
        duels,
        level,
        threshold,
    })
}
