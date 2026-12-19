//! G1 bridge to the labelled, independently generated KA-258 oracle.
#[path = "../../../frob-algebra/tests/characters.rs"]
mod oracle;

use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, TierTable,
};
use std::{panic, time::Instant};

fn characters(ctx: &mut Ctx) -> Outcome {
    let start = Instant::now();
    // Preserve the first exact mismatch in the receipt. A failed comparison
    // (including a malformed or unavailable oracle) never becomes a pass.
    let root = &ctx.workspace_root;
    match panic::catch_unwind(|| oracle::compare_tables(root)) {
        Ok((groups, peak)) => Outcome::pass(Measured::exact(
            "character_tables",
            format!(
                "presentations={groups} disagreements=0 peak_bits={peak} wall_us={}",
                start.elapsed().as_micros()
            ),
            "exact",
            "49 labelled tables and all signed and natural projector ranks and traces match",
        )),
        Err(payload) => {
            let detail = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("unknown oracle error");
            Outcome::fail(format!("KA-258: {detail}"))
        }
    }
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:KA-258@host",
        tier,
        site: Site::Host,
        gates: &["GATE-MARROW-02"],
        controls: &[],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: characters,
    });
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
