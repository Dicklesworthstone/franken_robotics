//! G1 bridge to the labelled, independently generated KA-258 oracle.
#[path = "../../../frob-algebra/tests/characters.rs"]
mod oracle;

use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, TierTable,
};
use std::panic;

// A wrong Fourier projector still has rank one. Check its label on a
// generator and on a fixed mode before running the complete KA-258 oracle.
// The additional counts have an independent signed-orbit (Reynolds) witness.
fn cyclic_controls() {
    use frob_algebra::{blocks::Presentation, irreps::Group};

    for n in [3, 5, 7] {
        let group = Group::family(Presentation::Cyclic(n)).expect("cyclic presentation");
        let action = group.elements();
        let table = group.characters().expect("cyclic characters");
        let count = table.count(action, action).expect("regular commutant");
        let free: usize = if frob_core::planted!(frob_conformance::planted::CATALOG, "cx-122") {
            count
                .input
                .iter()
                .map(|part| part.multiplicity.pow(2))
                .sum()
        } else {
            count.free_parameters
        };
        assert_eq!(
            free, count.reynolds_rank,
            "CX-122 C{n} Reynolds rank {} but observed {free} real parameters",
            count.reynolds_rank
        );

        let rotation = group.generators()[0];
        let class = group.class_map()[rotation];
        let row = table
            .rows()
            .iter()
            .position(|chi| chi.values[class].to_string() == "z")
            .expect("primitive character");
        let projector = if frob_core::planted!(frob_conformance::planted::CATALOG, "ka-067")
            || frob_core::planted!(frob_conformance::planted::CATALOG, "M8")
        {
            table.projector_without_conjugate(action, row)
        } else {
            table.projector(action, row)
        };
        let projector = projector.expect("cyclic projector");
        let trace = projector
            .trace_numerator(&action[rotation])
            .expect("rotation trace");
        let fixes = projector.fixes_fourier_mode(1).expect("primitive mode");
        assert!(
            trace.to_string() == format!("{n}*z") && fixes,
            "KA-067 KA-249 C{n} observed trace numerator {trace}, fixes mode one {fixes}, expected {n}*z and true"
        );
    }
}

fn characters(ctx: &mut Ctx) -> Outcome {
    // Preserve the first exact mismatch in the receipt. A failed comparison
    // (including a malformed or unavailable oracle) never becomes a pass.
    let root = &ctx.workspace_root;
    match panic::catch_unwind(|| {
        cyclic_controls();
        oracle::compare_tables(root)
    }) {
        Ok((groups, peak)) => Outcome::pass(Measured::exact(
            "character_tables",
            // Exact, so two runs must agree: no wall time in here.
            format!("presentations={groups} disagreements=0 peak_bits={peak}"),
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
