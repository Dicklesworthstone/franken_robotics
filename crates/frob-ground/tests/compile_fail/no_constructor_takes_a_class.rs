// Compile-fail fixture for `N30a-01` (`ADR-GROUND-08`, `OPEN-GROUND-5`):
// `frob-ground` exposes NO constructor accepting an `EvidenceClass`, so no
// `Tested`, `Certified`, or `Proved` Ground output can ever be constructed.

use frob_core::evidence::EvidenceClass;
use frob_ground::GroundResult;

fn main() {
    let _ = GroundResult::estimated(1u32, &[], EvidenceClass::Tested);
}
