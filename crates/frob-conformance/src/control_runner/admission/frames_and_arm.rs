//! `INT-FSIM-02` and `INT-FSIM-03` rows (`BD-032`): the frame maps of `fs-ga` and the dynamics of `fs-mbd`,
//! measured by `frob-fsim`'s built `admission` test.

use super::sibling::all_thresholds;
use crate::tiers::{Budget, Entry, Milestone, Site, Tier};

pub(super) fn extend(entries: &mut Vec<Entry>) {
    let frames = Entry {
        id: "airlock:frame-maps@referee",
        tier: Tier::G1KnownAnswers,
        site: Site::Referee,
        gates: &["INT-FSIM-02"],
        controls: &["NC-2808", "NC-2809"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |_| all_thresholds("INT-FSIM-02", "int_fsim_02::"),
    };
    entries.extend([
        frames,
        Entry {
            id: "airlock:two-joint-arm@referee",
            gates: &["INT-FSIM-03"],
            controls: &["NC-2810", "NC-2811", "NC-2812"],
            run: |_| all_thresholds("INT-FSIM-03", "int_fsim_03::"),
            ..frames
        },
    ]);
}
