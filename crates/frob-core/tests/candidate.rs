//! Unit test verifying `frob_core::candidate::Candidate` stays plain data (`N25a-01`, `INV-AUGUR-11`).

use frob_core::candidate::{Candidate, CandidateLabel, LaneId, Sensitivity, TrajectoryRef};
use frob_core::id::{DesignId, EpisodeId, hash_blob};
use frob_core::proof::Ratio;

#[test]
fn candidate_is_plain_data() {
    let design = DesignId::from_digest(hash_blob(b"modular-carrier-01"));
    let episode = EpisodeId::from_digest(hash_blob(b"nominal-wet-strip"));
    let lane = LaneId::new("synth.static-box");
    let label = CandidateLabel::new("carrier-v1");
    let nominal = TrajectoryRef {
        episode: episode.clone(),
        horizon_steps: 250,
    };
    let sensitivities = vec![Sensitivity {
        parameter: "axle_ratio".to_owned(),
        metric: "slip_margin".to_owned(),
        value: Ratio::new(3, 16).expect("non-zero denominator"),
    }];

    let c = Candidate {
        design: design.clone(),
        lane: lane.clone(),
        label: label.clone(),
        nominal: Some(nominal.clone()),
        sensitivities: sensitivities.clone(),
    };

    assert_eq!(c.design, design);
    assert_eq!(c.lane, lane);
    assert_eq!(c.lane.as_str(), "synth.static-box");
    assert_eq!(c.label, label);
    assert_eq!(c.label.as_str(), "carrier-v1");
    assert_eq!(c.nominal, Some(nominal));
    assert_eq!(c.sensitivities, sensitivities);
    assert_eq!(c.sensitivities[0].value, Ratio::new(3, 16).unwrap());
}
