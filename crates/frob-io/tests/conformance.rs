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
