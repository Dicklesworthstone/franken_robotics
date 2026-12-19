//! The owner's R15 amendment admits precisely one frozen CPU experiment.
//! All executable bytes, including imported Python modules, must belong
//! to the same registered and committed protocol before acquiring a slot.
use crate::e2e::sha256::sha256_hex;
use crate::pilots::{PILOTS_PATH, PilotStatus, schema::parse_register_raw};
use frob_core::envelope::{Demand, GIB};
use frob_core::id::hash_blob;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

const PILOT: &str = "PILOT-EQUIV-01";
const PROTOCOL: &str = "docs/pilots/PILOT-EQUIV-01.md";
const PROGRAM: &str = "tools/pilots/cortex_equiv/pilot.py";
const APPROVAL: &str = "registries/compute_envelope.toml";

pub(super) fn targets_pilot(cmd: &Command) -> bool {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .any(|arg| Path::new(arg).ends_with(PROGRAM))
}

pub(super) fn command_matches(cmd: &Command) -> bool {
    const PREFIX: [&str; 17] = [
        "run",
        "--offline",
        "--isolated",
        "--no-project",
        "--no-build",
        "--python",
        "3.12",
        "--with",
        "numpy==2.2.6",
        "--with",
        "mujoco==3.2.7",
        "--",
        "python",
        "-I",
        "-B",
        PROGRAM,
        "run",
    ];
    let mut args = cmd.get_args();
    if cmd.get_program() != OsStr::new("uv")
        || !PREFIX
            .iter()
            .all(|arg| args.next() == Some(OsStr::new(arg)))
    {
        return false;
    }
    let arm = args.next().and_then(OsStr::to_str);
    let seed = args.next().and_then(OsStr::to_str);
    args.next().is_none()
        && match arm {
            Some("raw" | "augment" | "equivariant" | "oversized") => {
                matches!(seed, Some("40217" | "57139" | "68351" | "78433" | "91463"))
            }
            Some("potency" | "nulls") => seed == Some("40217"),
            _ => false,
        }
}

fn committed(path: &Path) -> Result<Vec<u8>, String> {
    let disk = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let result = Command::new("git")
        .args(["show", "--no-textconv", &format!("HEAD:{}", path.display())])
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() || result.stdout != disk {
        return Err(format!("uncommitted pilot dependency {}", path.display()));
    }
    Ok(disk)
}

pub(super) fn check(name: &str, d: &Demand, cmd: &Command) -> Result<(), String> {
    if name != PILOT
        || d.scope != "gate:KILL-EQUIV"
        || d.devices != [0]
        || d.cores != 3
        || d.memory_bytes != 5 * GIB
        || d.wall_s_upper != 1200
        || !command_matches(cmd)
        || cmd.get_current_dir().is_some()
        || cmd.get_envs().next().is_some()
    {
        return Err("R15 requires the registered five-seed CPU command, device 0, 3 cores, 5 GiB and 1200 seconds".into());
    }
    // A changed HOME would create a second, empty meter. The owner record
    // comes from the OS rather than from the shell running the campaign.
    const VERIFY_HOME: &str = r#"
import os, pwd, sys
home = pwd.getpwuid(os.getuid()).pw_dir
sys.exit(0 if os.path.samefile(os.environ["HOME"], home) else 1)
"#;
    let owner = Command::new("python3")
        .args(["-I", "-B", "-c", VERIFY_HOME])
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if !owner.success() {
        return Err("R15 requires the account's original HOME".into());
    }
    if committed(Path::new(APPROVAL))?
        != include_bytes!("../../../../registries/compute_envelope.toml")
    {
        return Err("rebuild the launcher against the current approval".into());
    }
    let register = parse_register_raw(&committed(Path::new(PILOTS_PATH))?, PILOTS_PATH)
        .map_err(|e| e.to_string())?;
    let mut matching = register.all().iter().filter(|p| p.id == name);
    let row = matching.next().ok_or("pilot registration missing")?;
    let protocol = committed(Path::new(PROTOCOL))?;
    let digest = hash_blob(&protocol).to_hex();
    if matching.next().is_some()
        || row.status != PilotStatus::Registered
        || !row.results.is_empty()
        || !row.protocol.is_registered()
        || row.protocol.path != PROTOCOL
        || row.protocol.normalized_hash() != Some(digest.as_str())
    {
        return Err(
            "exactly one registered, unused, frozen protocol with matching hash is required".into(),
        );
    }
    let text = std::str::from_utf8(&protocol).map_err(|e| e.to_string())?;
    for rel in ["pilot.py", "policy.py", "robot.py", "analysis.py", "run.sh"] {
        let path = PathBuf::from(PROGRAM).with_file_name(rel);
        let digest = sha256_hex(&committed(&path)?);
        if !text.lines().any(|s| s == format!("{digest}  {rel}")) {
            return Err(format!(
                "pilot file {rel} does not match its frozen SHA-256 pin"
            ));
        }
    }
    Ok(())
}
