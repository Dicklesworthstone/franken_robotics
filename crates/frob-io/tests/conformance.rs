#![forbid(unsafe_code)]

//! Contract conformance & GATE-SKEL-01 Loss Report tests for `frob-io` (`RCB-07A`).

use std::fs;
use std::path::PathBuf;

use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_io::{LossSeverity, import_mjcf, import_urdf};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_and_l6_pass() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");
    let h2: Vec<&str> = md
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect();
    assert_eq!(
        h2,
        vec![
            "Purpose",
            "Inputs",
            "Outputs",
            "Invariants",
            "Refusals",
            "Determinism class",
            "Evidence class of outputs",
            "Validity domain",
            "Oracles",
            "Known gaps",
        ]
    );
    let sigs = public_signatures(crate_dir());
    let contract_toml =
        fs::read_to_string(crate_dir().join("contract.toml")).expect("read contract.toml");
    assert_no_bare_float(&sigs, &contract_toml);
}

#[test]
fn urdf_and_mjcf_importers_validate_models_and_emit_loss_reports_with_zero_silent_drops() {
    let urdf = r#"
<robot name="cart-2wd">
  <link name="chassis">
    <inertial>
      <mass value="8.5"/>
      <inertia ixx="0.4" iyy="0.5" izz="0.6"/>
    </inertial>
    <visual/>
  </link>
  <link name="left_wheel">
    <inertial>
      <mass value="0.45"/>
      <inertia ixx="0.002" iyy="0.003" izz="0.002"/>
    </inertial>
  </link>
  <joint name="left_axle" type="continuous">
    <parent link="chassis"/>
    <child link="left_wheel"/>
  </joint>
  <gazebo reference="chassis"/>
</robot>
"#;
    let u_out = import_urdf(urdf).expect("import URDF");
    assert_eq!(u_out.model.links.len(), 2);
    assert_eq!(u_out.model.joints.len(), 1);
    assert!(!u_out.loss_report.is_lossless());
    assert!(
        u_out
            .loss_report
            .entries
            .iter()
            .any(|e| e.tag == "gazebo" && e.severity == LossSeverity::UnsupportedTag)
    );
    assert!(
        u_out
            .loss_report
            .entries
            .iter()
            .any(|e| e.tag == "visual" && e.severity == LossSeverity::VisualOnly)
    );

    let mjcf = r#"
<mujoco model="cart-mjcf">
  <worldbody>
    <body name="chassis">
      <inertial mass="8.5" diaginertia="0.4 0.5 0.6"/>
      <geom type="box"/>
      <body name="left_wheel">
        <inertial mass="0.45" diaginertia="0.002 0.003 0.002"/>
        <joint name="left_axle" type="hinge"/>
      </body>
    </body>
  </worldbody>
  <tendon/>
</mujoco>
"#;
    let m_out = import_mjcf(mjcf).expect("import MJCF");
    assert_eq!(m_out.model.links.len(), 2);
    assert_eq!(m_out.model.joints.len(), 1);
    assert!(
        m_out
            .loss_report
            .entries
            .iter()
            .any(|e| e.tag == "tendon" && e.severity == LossSeverity::UnsupportedTag)
    );

    // Self-closing <link name="base_link"/> is preserved (never silently dropped)
    let urdf_self_closing = r#"
<robot name="dummy-root">
  <link name="base_link"/>
  <link name="chassis">
    <inertial>
      <mass value="4.0"/>
      <inertia ixx="0.2" iyy="0.2" izz="0.2"/>
    </inertial>
  </link>
  <joint name="root_fixed" type="fixed">
    <parent link="base_link"/>
    <child link="chassis"/>
  </joint>
</robot>
"#;
    let sc_out = import_urdf(urdf_self_closing).expect("import self-closing link URDF");
    assert_eq!(sc_out.model.links.len(), 2);
    assert_eq!(sc_out.model.links[0].name, "base_link");

    // Malformed MJCF diaginertia returns MalformedAttribute (never silently defaults)
    let bad_mjcf = r#"
<mujoco model="bad-diag">
  <worldbody>
    <body name="chassis">
      <inertial mass="8.5" diaginertia="0.4 bad 0.6"/>
    </body>
  </worldbody>
</mujoco>
"#;
    assert!(matches!(
        import_mjcf(bad_mjcf),
        Err(frob_io::ImportError::MalformedAttribute { .. })
    ));

    // Malformed or non-finite URDF off-diagonal inertia returns MalformedAttribute (zero silent drop)
    let nan_offdiag_urdf = r#"
<robot name="bad-offdiag">
  <link name="chassis">
    <inertial>
      <mass value="4.0"/>
      <inertia ixx="0.2" iyy="0.2" izz="0.2" ixy="NaN"/>
    </inertial>
  </link>
</robot>
"#;
    assert!(matches!(
        import_urdf(nan_offdiag_urdf),
        Err(frob_io::ImportError::MalformedAttribute { .. })
    ));
}

#[test]
fn importers_prevent_attr_collisions_populate_com_and_avoid_silent_drops() {
    // 1. URDF: attribute prefix collision (`myname=`/`subtype=`), inertial CoM parsing,
    //    non-zero rpy loss reporting, and unsupported joint type loss reporting.
    let urdf = r#"
<robot myname="wrong" name="quad-test">
  <link myname="bad" name="torso">
    <inertial>
      <origin xyz="0.1 -0.2 0.3" rpy="0.25 0 0"/>
      <mass value="6.5"/>
      <inertia ixx="0.3" iyy="0.4" izz="0.5"/>
    </inertial>
  </link>
  <link name="hip"/>
  <joint subtype="fixed" name="torso_to_hip" type="planar">
    <origin xyz="0.2 0 0" rpy="0 0 0"/>
    <parent link="torso"/>
    <child link="hip"/>
  </joint>
</robot>
"#;
    let out = import_urdf(urdf).expect("import URDF with CoM and planar joint");
    assert_eq!(out.model.name, "quad-test");
    assert_eq!(out.model.links[0].name, "torso");
    assert_eq!(out.model.links[0].com_xyz_m, [0.1, -0.2, 0.3]);
    assert!(out.loss_report.entries.iter().any(
        |e| e.tag == "inertial/origin@rpy" && e.severity == LossSeverity::DynamicsApproximated
    ));
    assert!(
        out.loss_report
            .entries
            .iter()
            .any(|e| e.tag == "origin@xyz" && e.severity == LossSeverity::DynamicsApproximated)
    );
    assert!(
        out.loss_report
            .entries
            .iter()
            .any(|e| e.tag == "joint@type" && e.severity == LossSeverity::DynamicsApproximated)
    );

    // 2. MJCF: <inertial> after a nested child </body> binds to the active parent body (NOT the closed child),
    //    populates parent com_xyz_m from pos, and logs fullinertia + root joint + unsupported ball joint.
    let mjcf = r#"
<mujoco model="nested-order">
  <worldbody>
    <body name="torso">
      <joint name="root_free" type="free"/>
      <body name="left_leg" pos="0 0.15 0">
        <inertial pos="0 0 -0.1" mass="1.2" diaginertia="0.01 0.01 0.01"/>
        <joint name="hip_ball" type="ball"/>
      </body>
      <inertial pos="0.05 0.0 0.12" mass="7.5" diaginertia="0.4 0.5 0.6" fullinertia="0.4 0.5 0.6 0.01 0 0"/>
    </body>
  </worldbody>
</mujoco>
"#;
    let mj = import_mjcf(mjcf).expect("import nested MJCF");
    let torso = mj
        .model
        .links
        .iter()
        .find(|l| l.name == "torso")
        .expect("torso link");
    let leg = mj
        .model
        .links
        .iter()
        .find(|l| l.name == "left_leg")
        .expect("left_leg link");
    assert!(
        (torso.mass.value() - 7.5).abs() < 1e-12,
        "parent inertial after nested child must bind to torso, got {}",
        torso.mass.value()
    );
    assert!(
        (leg.mass.value() - 1.2).abs() < 1e-12,
        "child leg mass must not be overwritten by parent inertial, got {}",
        leg.mass.value()
    );
    assert_eq!(torso.com_xyz_m, [0.05, 0.0, 0.12]);
    assert_eq!(leg.com_xyz_m, [0.0, 0.0, -0.1]);
    for expected_tag in [
        "joint@root",
        "body@pos",
        "joint@type",
        "inertial@fullinertia",
    ] {
        assert!(
            mj.loss_report
                .entries
                .iter()
                .any(|e| e.tag == expected_tag && e.severity == LossSeverity::DynamicsApproximated),
            "missing expected DynamicsApproximated loss `{expected_tag}`: {:?}",
            mj.loss_report.entries
        );
    }

    // 3. MJCF body orientation (`quat`/`euler`) and multi-DOF stacked `<joint>` on a single body
    //    must be reported in LossReport instead of silently dropped or overwriting the first joint.
    let mjcf_multi = r#"
<mujoco model="multi-dof-body">
  <worldbody>
    <body name="torso">
      <inertial mass="5.0" diaginertia="0.2 0.2 0.2"/>
      <body name="hip" quat="0.7071 0 0 0.7071">
        <inertial mass="1.0" diaginertia="0.01 0.01 0.01"/>
        <joint name="hip_pitch" type="hinge"/>
        <joint name="hip_roll" type="slide"/>
      </body>
    </body>
  </worldbody>
</mujoco>
"#;
    let multi = import_mjcf(mjcf_multi).expect("import multi-dof MJCF");
    let hip_joint = multi
        .model
        .joints
        .iter()
        .find(|j| j.child == "hip")
        .expect("hip joint preserved");
    assert_eq!(hip_joint.name, "hip_pitch");
    assert!(matches!(hip_joint.kind, frob_model::JointKind::Revolute));
    for expected_tag in ["body@quat", "joint@multi-dof"] {
        assert!(
            multi
                .loss_report
                .entries
                .iter()
                .any(|e| e.tag == expected_tag && e.severity == LossSeverity::DynamicsApproximated),
            "missing expected DynamicsApproximated loss `{expected_tag}`: {:?}",
            multi.loss_report.entries
        );
    }
}
