//! FD-FMCP-01. BD-037 runs this fixture explicitly before and after pin adoption.

use std::process::Command;

#[test]
#[ignore = "FD-FMCP-01 builds the pinned FastMCP probe and must fail before adoption"]
#[allow(
    clippy::print_stdout,
    reason = "libtest --show-output records the successful pinned build"
)]
fn sibling_channel_equals_t() {
    // A worker-built test binary may be executed in the primary checkout.
    let cwd = std::env::current_dir().expect("test working directory");
    let root = cwd
        .ancestors()
        .find(|dir| dir.join("franken-stack.lock").is_file())
        .expect("run from the FrankenRobotics workspace");
    let output = Command::new("python3")
        .arg("-B")
        .arg(root.join("tests/upstream/FD-FMCP-01/probe.py"))
        .arg("fixture")
        .output()
        .expect("start the pinned FastMCP probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let built = "FD-FMCP-01 probe_builds_on_t_honouring_rust_version ";
    let mut records = stdout.lines().filter(|line| line.starts_with(built));
    let record = records.next();
    assert!(
        output.status.success() && record.is_some() && records.next().is_none(),
        "FD-FMCP-01 probe exited with {}\n{stdout}\n{stderr}",
        output.status
    );
    println!("{}", record.expect("one build record"));
}
