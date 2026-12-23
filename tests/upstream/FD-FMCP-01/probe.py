"""Read the FastMCP pin, stage its exact sources and verify FD-FMCP-01 observations."""

import argparse
from collections import Counter
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT))
from scripts.admission import fsim_candidate as source

ENVELOPE = ROOT / "scripts/lib/envelope.sh"
# crates.io index checksum of fastmcp-rust 0.13.0.
REGISTRY_SHA256 = "db3592f65cabd37bddff7a30e848068e001f32cdb7c87407f1c53ee1051df34c"


def read_toml(path):
    with path.open("rb") as stream:
        return tomllib.load(stream)


def parse_json(raw, origin):
    try:
        return json.loads(raw)
    except json.JSONDecodeError as error:
        raise ValueError(f"invalid JSON from {origin}: {error}") from error


def pin(root=ROOT):
    """Read tracked bytes at the lock revision, even if the sibling has moved."""
    stack = read_toml(root / "franken-stack.lock")
    rows = [r for r in stack["foundation"] if r["id"] == "FD-FMCP"]
    if len(rows) != 1 or rows[0]["path"] != "../fastmcp_rust":
        raise ValueError("expected exactly one FD-FMCP at ../fastmcp_rust")
    row = rows[0]
    repo = root.parent / "fastmcp_rust"
    rev = row["git_rev"]
    if source.object_id(repo, rev, "commit") != rev:
        raise ValueError("FD-FMCP must pin a commit")

    def pinned(name):
        return tomllib.loads(source.git(repo, "cat-file", "blob", f"{rev}:{name}").decode())

    channel = pinned("rust-toolchain.toml")["toolchain"]["channel"]
    manifest = pinned("Cargo.toml")["workspace"]
    toolchain = read_toml(root / "rust-toolchain.toml")["toolchain"]["channel"]
    if stack["toolchain"] != toolchain:
        raise ValueError("FrankenRobotics toolchain disagrees with franken-stack.lock")
    if row["toolchain"] != channel or row["version"] != "=" + manifest["package"]["version"]:
        raise ValueError("FD-FMCP row disagrees with the pinned toolchain or package version")
    return {
        "revision": rev,
        "toolchain": toolchain,
        "channel": channel,
        "msrv": manifest["package"]["rust-version"],
        "asupersync": manifest["dependencies"]["asupersync"]["version"],
    }


def signature(facts):
    return (f"FD-FMCP-01 sibling_channel_equals_t revision={facts['revision']} "
            f"observed={facts['channel']} expected={facts['toolchain']}")


def check_baseline(facts, baseline):
    """Only the recorded mismatch can be counted as the pre-adoption failure."""
    expected = {
        "upstream": "FD-FMCP-01",
        "observed_at": facts["revision"],
        "assertion": "sibling_channel_equals_t",
        "observed": facts["channel"],
        "expected": facts["toolchain"],
    }
    if baseline != expected or facts["channel"] == facts["toolchain"]:
        raise ValueError("pin no longer reproduces expected.toml")


def phase_for_pin(facts, baseline):
    """The suite runner sends no arguments. Recognize only T or the recorded mismatch."""
    if facts["channel"] == facts["toolchain"]:
        return "post"
    check_baseline(facts, baseline)
    return "pre"


def compiler_supports(msrv, rustc):
    required = re.fullmatch(r"(\d+)\.(\d+)(?:\.(\d+))?", msrv)
    actual = re.match(r"rustc (\d+)\.(\d+)\.(\d+)(?:-|\s|$)", rustc)
    if not required or not actual:
        raise ValueError(f"invalid rust-version {msrv!r} or compiler version {rustc!r}")
    return tuple(map(int, actual.groups())) >= tuple(map(int, required.groups("0")))


def stage(facts, dest):
    """Export to a fresh directory. Check every blob before extracting it."""
    repo = ROOT.parent / "fastmcp_rust"
    rev = facts["revision"]
    dest.mkdir()
    archive = dest / "source.tar.gz"
    source.export(repo, rev, archive, source.inventory(repo, rev))
    sibling = dest / "fastmcp_rust"
    with tarfile.open(archive, "r:gz") as tar:
        tar.extractall(sibling, filter="data")
    seed_probe(dest / "probe", sibling)


def seed_probe(probe, sibling):
    probe.mkdir()
    shutil.copyfile(HERE / "Cargo.toml.in", probe / "Cargo.toml")
    shutil.copyfile(HERE / "probe.rs", probe / "probe.rs")
    # Cargo can prune the workspace-only entries during initial resolution.
    # All subsequent builds use --locked on this private copy.
    shutil.copyfile(sibling / "Cargo.lock", probe / "Cargo.lock")


def stage_registry(dest):
    """Synthetic consumer, with the actual published dependency and no path patch."""
    # A fresh resolution refuses the yanked serde 1.0.229 before reaching
    # check-deps. Seed only this negative control with the published lock.
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    packages = home.glob("registry/cache/*/fastmcp-rust-0.13.0.crate")
    crate = next((p for p in packages if hashlib.sha256(p.read_bytes()).hexdigest() == REGISTRY_SHA256), None)
    if not crate:
        raise ValueError("need the checksummed fastmcp-rust 0.13.0 crate in the offline Cargo cache")
    with tarfile.open(crate, "r:gz") as package:
        lock = package.extractfile("fastmcp-rust-0.13.0/Cargo.lock").read()
    dest.mkdir()
    (dest / "Cargo.lock").write_bytes(lock)
    (dest / "Cargo.toml").write_text(
        '[workspace]\nresolver = "3"\nmembers = ["surface/frob-mcp"]\n'
    )
    consumer = dest / "surface/frob-mcp"
    consumer.mkdir(parents=True)
    (consumer / "Cargo.toml").write_text(
        '[package]\nname = "frob-mcp"\nversion = "0.0.0"\nedition = "2024"\n'
        '[package.metadata.frob]\nlayer = 7\nrank = 1\n'
        '[lib]\npath = "probe.rs"\n'
        '[dependencies]\nfastmcp-rust = "=0.13.0"\n'
    )
    shutil.copyfile(HERE / "probe.rs", consumer / "probe.rs")
    for name in ("franken-stack.lock", "registries/siblings.toml", "crates/frob-fsim/contract.toml"):
        (dest / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / name, dest / name)


def plant_msrv(dest, facts):
    """A second private workspace differs from the control only in its minimum."""
    original = dest.parent / "fastmcp_rust"
    manifest = (original / "Cargo.toml").read_text()
    declaration = f'rust-version = "{facts["msrv"]}"'
    if manifest.count(declaration) != 1:
        raise ValueError("expected one workspace rust-version for the MSRV control")
    shutil.copytree(original, dest, ignore=lambda p, _: ["Cargo.toml"] if Path(p) == original else [])
    (dest / "Cargo.toml").write_text(manifest.replace(declaration, 'rust-version = "1.200"'))
    minimum = read_toml(dest / "Cargo.toml")["workspace"]["package"]["rust-version"]
    if minimum != "1.200":
        raise ValueError("minimum was not planted in the workspace package")
    facade = read_toml(dest / "crates/fastmcp/Cargo.toml")["package"]
    if facade["rust-version"] != {"workspace": True}:
        raise ValueError("the facade does not inherit the planted workspace minimum")
    return minimum


def verify_no_bypass(root=ROOT):
    flag = b"--ignore-rust-version"
    assertion = b'assert "' + flag + b'" not in r["argv"], r["argv"]'
    for directory in (root / "scripts", root / "crates/xtask"):
        for path in directory.rglob("*"):
            if not path.is_file() or "__pycache__" in path.parts:
                continue
            for n, line in enumerate(path.read_bytes().splitlines(), 1):
                # The matrix's own negative test explicitly forbids this flag in argv.
                if path == root / "scripts/admission/tests/toolchain_matrix_test.sh" and line.strip() == assertion:
                    continue
                if flag in line:
                    raise ValueError(f"minimum-version bypass in {path}:{n}")


def registry_package_is_refused(report):
    if (report["schema"] != "frob.xtask.report/1" or report["check"] != "check-deps"
            or report["ok"] is not False):
        return False
    return any(
        row["rule"] == "asup.v0_5_0"
        and row["path"] == "surface/frob-mcp/Cargo.toml"
        and row["subject"] == "frob-mcp -> fastmcp-rust -> asupersync@0.5.0"
        for row in report["findings"]
    )


def check_graph(metadata, dest, facts):
    """A registry facade or an unused path dependency cannot prove compatibility."""
    nodes = {n["id"]: n["dependencies"] for n in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    facade, = (p for p in metadata["packages"] if p["name"] == "fastmcp-rust")
    manifest = dest / "fastmcp_rust/crates/fastmcp/Cargo.toml"
    if (facade["id"] not in nodes[root] or facade["source"] is not None
            or Path(facade["manifest_path"]).resolve() != manifest.resolve()):
        raise ValueError("probe did not directly resolve the pinned FastMCP facade")
    runtime, = (p for p in metadata["packages"] if p["name"] == "asupersync")
    if runtime["id"] not in nodes[facade["id"]] or "=" + runtime["version"] != facts["asupersync"]:
        raise ValueError("asupersync is not the version required by the pinned facade")
    return runtime["version"]


def probe_builds_on_t_honouring_rust_version(facts):
    """Resolve once in scratch, compile with the lock, then audit the actual graph."""
    env = dict(os.environ, FROB_REPO_ROOT=str(ROOT), RCH_REQUIRE_REMOTE="1",
               RCH_ENV_ALLOWLIST="RUSTUP_TOOLCHAIN,CARGO_BUILD_JOBS", CARGO_BUILD_JOBS="2",
               RUSTUP_TOOLCHAIN=facts["toolchain"], E2E_BEAD="FD-FMCP-01")
    base = ROOT / "target/upstream-scratch"
    base.mkdir(parents=True, exist_ok=True)
    target = subprocess.check_output(
        [ENVELOPE, "target-dir", f"frob-fmcp-probe-{os.getpid()}"], text=True, env=env, timeout=30
    ).strip()
    env["CARGO_TARGET_DIR"] = target
    for path, gib in [(base, "2"), (target, "5")]:
        subprocess.run([ENVELOPE, "disk-preflight", str(path), gib], check=True, env=env, timeout=30)
    dest = Path(tempfile.mkdtemp(prefix="fmcp-", dir=base)) / facts["revision"]
    stage(facts, dest)
    work = dest / "probe"

    def query(*args, cwd=work):
        return subprocess.check_output(args, cwd=cwd, env=env, timeout=120, text=True)

    version = query("rustc", "-V").strip()
    if not compiler_supports(facts["msrv"], version):
        raise ValueError(f"{version} does not support rust-version {facts['msrv']}")
    def resolve(directory):
        raw = query("cargo", "metadata", "--format-version", "1", "--offline", cwd=directory)
        return check_graph(parse_json(raw, "cargo metadata"), dest, facts)

    runtime = resolve(work)
    lockfile = work / "Cargo.lock"
    before = lockfile.read_bytes()
    subprocess.run(
        [ENVELOPE, "run", "--class", "E0", "--cores", "2", "--mem-gib", "12",
         "--wall-s", "1500", "--", "rch", "exec", "--require-remote", "--",
         "cargo", "build", "--locked", "-j", "2"],
        cwd=work, env=env, check=True, timeout=1560,
    )
    tree = query("cargo", "tree", "--locked", "--offline", "-d")
    if re.search(r"^asupersync v", tree, re.MULTILINE):
        raise ValueError(f"duplicate asupersync in probe\n{tree}")
    if before != lockfile.read_bytes():
        raise ValueError("probe Cargo.lock changed during the locked build")
    repeat = dest / "repeat"
    seed_probe(repeat, dest / "fastmcp_rust")
    resolve(repeat)
    if (repeat / "Cargo.lock").read_bytes() != before:
        raise ValueError("independent probe resolutions produced different Cargo.lock bytes")
    print(f"FD-FMCP-01 probe_builds_on_t_honouring_rust_version revision={facts['revision']} "
          f"asupersync={runtime} lock_sha256={hashlib.sha256(before).hexdigest()} "
          f"compiler={version}", flush=True)


def check_fixture(facts, phase, output):
    """Require a completed libtest and a successful build of this pin in both phases."""
    before = phase == "pre"
    result = "FAILED" if before else "ok"
    count = "0 passed; 1 failed" if before else "1 passed; 0 failed"
    lines = output.splitlines()
    marker = "FD-FMCP-01 probe_builds_on_t_honouring_rust_version "
    records = [s for s in lines if s.startswith(marker)]
    expected = f"{marker}revision={facts['revision']} asupersync={facts['asupersync'].removeprefix('=')} "
    if (lines.count(f"test sibling_channel_equals_t ... {result}") != 1
            or sum(s.startswith("test result:") for s in lines) != 1
            or not any(s.startswith(f"test result: {result}. {count};") for s in lines)
            or len(records) != 1 or not records[0].startswith(expected)):
        raise ValueError("expected exactly one completed pinned probe and its libtest result")
    match = re.fullmatch(r"lock_sha256=([a-f0-9]{64}) compiler=(.+)", records[0][len(expected):])
    if not match or not compiler_supports(facts["msrv"], match[2]):
        raise ValueError("missing lock hash or incompatible compiler for the pinned probe")
    if before:
        check_baseline(facts, read_toml(HERE / "expected.toml"))
        if lines.count(signature(facts)) != 1:
            raise ValueError("fixture failed for a reason other than the recorded channel mismatch")
    elif facts["channel"] != facts["toolchain"]:
        raise ValueError("post-adoption channel differs from T")
    return match[1]


def server_counts(directory):
    """Read the official runner's per-scenario records, excluding duplicate runs."""
    scenarios = set()
    counts = Counter(SUCCESS=0, FAILURE=0, WARNING=0, INFO=0)
    for file in sorted(directory.rglob("checks.json")):
        name = re.sub(r"-\d{4}-\d{2}-\d{2}T[\d-]+Z$", "", file.parent.name)
        if not name.startswith("server-") or name in scenarios:
            raise ValueError(f"unexpected or repeated server scenario {name}")
        scenarios.add(name)
        checks = parse_json(file.read_bytes(), file)
        if not isinstance(checks, list) or not checks:
            raise ValueError(f"empty or malformed scenario {name}")
        seen = set()
        for check in checks:
            if not isinstance(check, dict) or not isinstance(check.get("status"), str):
                raise ValueError(f"malformed check in {name}")
            key = check.get("id") or check.get("name")
            status = check["status"].upper()
            if not isinstance(key, str) or not key.strip() or key in seen or status not in counts:
                raise ValueError(f"unidentified, repeated or invalid check in {name}: {key!r}")
            seen.add(key)
            counts[status] += 1
    if not scenarios:
        raise ValueError("no server checks found")
    return dict(counts, scenarios=len(scenarios), total=sum(counts.values()))


def check_doctor(report, status):
    section = report["result"]["upstream"]
    if section["status"] != "ok":
        raise ValueError("upstream doctor section was skipped or had findings")
    rows = [row for group in section.values() if isinstance(group, list)
            for row in group if isinstance(row, dict) and row.get("id") == "FD-FMCP-01"]
    if len(rows) != 1 or rows[0]["status"] != status:
        raise ValueError(f"doctor must show FD-FMCP-01 once with registry status {status}")


def upstream_row(root):
    registry = read_toml(root / "registries/upstream.toml")
    rows = [r for r in registry.get("item", []) if r["id"] == "FD-FMCP-01"]
    if registry["schema"] != "frob.upstream/1" or len(rows) != 1:
        raise ValueError("expected one FD-FMCP-01 item in the upstream registry")
    return rows[0]


def read_receipt(root):
    digest = (root / "receipts/HEAD").read_text().strip()
    if not re.fullmatch("[a-f0-9]{64}", digest):
        raise ValueError("invalid stack receipt digest")
    path = root / "receipts" / (digest + ".json")
    if source.pinned.blake3(path) != digest:
        raise ValueError("stack receipt digest mismatch")
    return digest, parse_json(path.read_bytes(), path)


def check_adoption(facts, root=ROOT):
    row = upstream_row(root)
    gate = (root / "scripts/e2e/int_fmcp_01.sh").is_file()
    baseline = read_toml(HERE / "expected.toml")
    if (row["status"] not in ("adopted", "landed") or (not gate and row["status"] != "landed")
            or row["bead"] != "FD-FMCP-01" or row["repo"] != ["fastmcp_rust"]
            or row["observed_at"] != baseline["observed_at"] or row["priority"] != "P0"
            or not all(row[field] for field in ("change", "interim_posture", "switch_over"))
            or row["admission_test"] != "INT-FMCP-01"
            or row["fixture"].rstrip("/") != "tests/upstream/FD-FMCP-01"
            or not isinstance(row["mirror"], list) or len(row["mirror"]) != 1 or not row["mirror"][0].strip()):
        raise ValueError("incomplete FastMCP switch-over record")
    repo = root.parent / "fastmcp_rust"
    if source.ancestry(repo, baseline["observed_at"], facts["revision"]) != "fast-forward":
        raise ValueError("FastMCP pin did not advance from the original incompatible commit")
    if source.git(repo, "rev-parse", "HEAD").decode().strip() != facts["revision"] or source.git(
            repo, "status", "--porcelain", "--untracked-files=no"):
        raise ValueError("FastMCP is off-pin or dirty")
    digest, receipt = read_receipt(root)
    entry, = (s for s in receipt["siblings"] if s["fd"] == "FD-FMCP")
    core, = (lock for lock in receipt["lockfiles"] if lock["workspace"] == "core")
    if (receipt["schema"] != "frob.stack-receipt/1" or entry["rev"] != facts["revision"]
            or receipt["repo_dirty"] is not False or any(s["dirty"] is not False for s in receipt["siblings"])
            or core["hash"] != source.pinned.blake3(root / "Cargo.lock")
            or receipt["toolchain"] != facts["toolchain"]
            or facts["toolchain"] != facts["channel"]):
        raise ValueError("stack receipt does not bind the clean FastMCP pin on T")
    # A receipt captured before the pin commit cannot attest to the switch.
    rev = source.object_id(root, receipt["repo_rev"], "commit")
    at_receipt = tomllib.loads(source.git(root, "cat-file", "blob", f"{rev}:franken-stack.lock").decode())
    pinned, = (r for r in at_receipt["foundation"] if r["id"] == "FD-FMCP")
    if pinned["git_rev"] != facts["revision"] or pinned["toolchain"] != facts["toolchain"]:
        raise ValueError("stack receipt predates the FastMCP pin move")
    records = (root / "DEPENDENCY_ADMISSION.md").read_text().split("\n### ")
    if not any("FD-FMCP" in section and facts["revision"] in section and digest in section
               for section in records):
        raise ValueError("no FastMCP admission record cites this pin and stack receipt")
    return {"status": row["status"], "receipt": digest}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=(
        "inspect", "channel", "baseline", "stage", "fixture", "registry", "refusal",
        "libtest", "adoption", "counts", "msrv", "no-bypass", "doctor",
    ))
    parser.add_argument("--dest", type=Path)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--phase", choices=("pre", "post"))
    args = parser.parse_args()
    if args.action == "no-bypass":
        verify_no_bypass()
        return 0
    if args.action in ("counts", "libtest", "refusal", "doctor") and not args.report:
        parser.error(f"{args.action} requires --report")
    if args.action == "doctor":
        check_doctor(parse_json(args.report.read_bytes(), args.report), upstream_row(ROOT)["status"])
        return 0
    if args.action == "counts":
        print(json.dumps(server_counts(args.report), sort_keys=True))
        return 0
    if args.action == "refusal":
        if not registry_package_is_refused(parse_json(args.report.read_bytes(), args.report)):
            raise ValueError("expected check-deps to name fastmcp-rust and asupersync 0.5.0")
        return 0
    facts = pin()
    if args.action == "inspect":
        facts["receipt"], _ = read_receipt(ROOT)
        facts["phase"] = phase_for_pin(facts, read_toml(HERE / "expected.toml"))
    if args.action == "adoption":
        print(json.dumps(check_adoption(facts), sort_keys=True))
        return 0
    if args.action == "libtest":
        if not args.phase:
            parser.error("libtest requires --phase")
        facts["lock_sha256"] = check_fixture(facts, args.phase, args.report.read_text())
    if args.action == "fixture":
        probe_builds_on_t_honouring_rust_version(facts)
    if args.action in ("channel", "fixture") and facts["channel"] != facts["toolchain"]:
        print(signature(facts), file=sys.stderr)
        return 1
    if args.action == "baseline":
        check_baseline(facts, read_toml(HERE / "expected.toml"))
    if args.action in ("stage", "registry", "msrv"):
        if not args.dest or not args.dest.resolve().is_relative_to(ROOT / "target/upstream-scratch"):
            parser.error("use a fresh destination under target/upstream-scratch")
        if args.action == "stage":
            stage(facts, args.dest)
        elif args.action == "registry":
            stage_registry(args.dest)
        else:
            facts["raised_msrv"] = plant_msrv(args.dest, facts)
            compiler = subprocess.check_output(["rustc", "-V"], text=True, timeout=30).strip()
            facts["compiler"] = compiler
            facts["supports_original"] = compiler_supports(facts["msrv"], compiler)
            facts["supports_raised"] = compiler_supports(facts["raised_msrv"], compiler)
    print(json.dumps(facts, sort_keys=True))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (KeyError, OSError, ValueError, TypeError, subprocess.SubprocessError, tarfile.TarError) as exc:
        print(f"FD-FMCP-01 could not inspect the pin: {exc}", file=sys.stderr)
        sys.exit(2)
