"""BD-380. Bind stock Lean elaboration to the independent checker at FD-FLN."""

import argparse
import hmac
import json
import math
import os
import platform
import re
import shutil
import subprocess
import sys
import time
import tomllib
from datetime import datetime, timezone
from pathlib import Path

import checker
import records
from checker import MAX_BYTES

LEAN = Path(__file__).resolve().parents[1]
ROOT = LEAN.parent
TRIPLE = "x86_64-unknown-linux-gnu"
MATHLIB = "leanprover-community/mathlib4"
AXIOMS = ("propext", "Quot.sound", "Classical.choice")
TRIVIAL = "Frob.Admission.Trivial"
PORT = "Frob.Admission.Port"
TWINS = {
    "tests.admission.PortTwinSorry": "policy: sorry",
    "tests.admission.PortTwinAxiom": "policy: axiom",
    "tests.admission.PortTwinNativeDecide": "policy: native_decide",
}


def linux():
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise ValueError(f"FD-FLN requires {TRIPLE}")


def write_json(path, obj):
    with path.open("x") as stream:
        json.dump(obj, stream, sort_keys=True, ensure_ascii=False)
        stream.write("\n")


class Commands:
    """Keep full output and a time-stamped argv log for each independent run."""

    def __init__(self, directory, seconds):
        self.log = directory / "commands"
        self.log.mkdir(parents=True)
        self.deadline = time.monotonic() + seconds
        self.events = []

    def run(self, stage, args, *, expected=0, measure=False, stdin=None):
        argv = list(map(str, args))
        command = argv
        if measure:
            rss = self.log / (stage + ".rss")
            command = ["/usr/bin/time", "-f", "%M", "-o", str(rss), "--", *argv]
        ts = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
        start = time.monotonic()
        print(f"{stage}: {argv!r}", file=sys.stderr, flush=True)
        result = subprocess.run(command, cwd=LEAN, input=stdin, capture_output=True, text=True,
                                timeout=max(1, self.deadline - start))
        elapsed = math.ceil(1000 * (time.monotonic() - start))
        if result.stderr:
            print(result.stderr, file=sys.stderr, end="")
        event = {"ts": ts, "stage": stage, "argv": argv, "exit": result.returncode, "wall_ms": elapsed}
        self.events.append(event.copy())
        event.update(stdout=result.stdout, stderr=result.stderr)
        if stdin is not None:
            event["stdin"] = stdin
        if measure and result.returncode == 0:
            event["peak_rss_kib"] = int(rss.read_text())
        write_json(self.log / (stage + ".json"), event)
        if result.returncode != expected:
            print(result.stdout, file=sys.stderr)
            raise ValueError(f"{stage} exited {result.returncode}, expected {expected}, see {self.log}")
        return event

    def report(self, stage, args, *, rejection=False):
        event = self.run(stage, args, expected=1 if rejection else 0)
        return json.loads(event["stderr" if rejection else "stdout"])


def olean(module):
    return Path(*module.split(".")).with_suffix(".olean")


def compile_lean(dest, pins):
    """Executed by rch on Linux. Return only the exact closed sets and their diagnostics."""
    linux()
    if shutil.disk_usage(LEAN).free < 16 * 1024**3:
        raise ValueError("insufficient free space for the Mathlib cache and closures")
    os.environ.update(LEAN_NUM_THREADS="1", MATHLIB_NO_CACHE_ON_UPDATE="1")
    calls = Commands(dest, 1800)
    version = calls.run("lean-version", ["lean", "--version"])["stdout"]
    revision = calls.run("lean-revision", ["lean", "--githash"])["stdout"].strip()
    if revision != pins["lean_commit"] or TRIPLE not in version:
        raise ValueError(f"wrong Lean compiler: {version}")
    manifest = LEAN / "lake-manifest.json"
    sources = checker.compiler_inputs(LEAN)
    calls.run("build-trivial", ["lake", "build", TRIVIAL])
    for package in json.loads(manifest.read_text())["packages"]:
        path = LEAN / ".lake/packages" / package["name"]
        revision = calls.run("pin-" + package["name"], ["git", "-C", path, "rev-parse", "HEAD"])
        if revision["stdout"].strip() != commit(package["rev"]):
            raise ValueError(f"wrong Lake dependency at {path}")
    calls.run("mathlib", ["lake", "exe", "cache", "get", "Mathlib.Tactic.Ring.RingNF",
                          "Mathlib.Data.ZMod.Defs"])
    calls.run("build-port", ["lake", "build", PORT])
    calls.run("build-library", ["lake", "build", "Frob"])
    if checker.sha256(manifest) != sources["lake-manifest.json"]:
        raise ValueError("Lake changed the pinned manifest")
    for package in json.loads(manifest.read_text())["packages"]:
        path = LEAN / ".lake/packages" / package["name"]
        changes = calls.run("tree-" + package["name"],
                            ["git", "-C", path, "status", "--porcelain", "--untracked-files=normal"])
        if changes["stdout"]:
            raise ValueError(f"dirty Lake dependency at {path}: {changes['stdout']}")
    # Check the full statement separately. A theorem over ZMod 2 cannot fill this hole.
    calls.run("statements", ["lake", "env", "lean", "-j1", "--stdin"], stdin=(
        "import Frob\n"
        "example : (2 : Nat) + 2 = 4 := frob_trivial\n"
        "example {K : Type} [CommRing K] (r e₂ f₁ : K) : "
        "(-(r * e₂)) * f₁ + e₂ * (r * f₁) = 0 := gear_power_balance r e₂ f₁\n"
    ))
    build = LEAN / ".lake/build/lib/lean"
    inspect = ["lake", "env", "lean", "-j1", "--run", "tools/Inspect.lean"]
    seen = {}
    roots = {}
    for module in (TRIVIAL, PORT, *TWINS):
        relative = olean(module)
        artifact = build / relative
        if module in TWINS:
            artifact.parent.mkdir(parents=True, exist_ok=True)
            calls.run("compile-" + module, ["lake", "env", "lean", "-j1", "-o", artifact,
                                            relative.with_suffix(".lean")])
        theorem = "frob_trivial" if module == TRIVIAL else "gear_power_balance"
        info = calls.report("inspect-" + module, [*inspect, "inspect", module, theorem])
        checker.require(info, theorem=theorem)
        count = checker.copy_closure(info, dest / "artifacts", module, artifact, seen, project=LEAN)
        roots[module] = checker.sha256(artifact)
        print(f"{module}: {count} modules, axioms={info['axioms']}", file=sys.stderr)
    calls.run("mutate", [*inspect, "tamper", build / olean(PORT),
                         build / olean("tests.admission.PortTwinAxiom"),
                         dest / "port_twin_tampered.olean"])
    compiler = {"host": platform.node(), "pins": pins, "sources": sources,
                "manifest_sha256": sources["lake-manifest.json"], "roots": roots,
                "mutant": checker.sha256(dest / "port_twin_tampered.olean")}
    checker.check_compiler(compiler, LEAN, pins)
    write_json(dest / "compiler.json", compiler)


def unique(items, name):
    matches = list(items)
    if len(matches) != 1:
        raise ValueError(f"expected exactly one {name}, found {len(matches)}")
    return matches[0]


def commit(value):
    if not re.fullmatch("[0-9a-f]{40}", value):
        raise ValueError(f"invalid commit {value!r}")
    return value


def check_whitelist(project):
    rows = (project / "axioms.whitelist").read_text().splitlines()
    if tuple(rows) != AXIOMS:
        raise ValueError("unexpected axiom whitelist")
    return rows


def check_pins(project, fln, suite, manifest_path=None):
    rows = [line.partition("#")[0].split() for line in suite.splitlines()]

    def row(name):
        return unique((r[1:] for r in rows if r and r[0] == name), name)

    def package(name, repo):
        source, *fields = row(name)
        values = dict(field.split("=", 1) for field in fields)
        if source != repo or len(values) != len(fields):
            raise ValueError(f"unexpected {name} pin for {repo}")
        commit(values["commit"])
        return values

    if row("schema") != ["fln-suite-lock/1"] or ["target", TRIPLE] not in rows:
        raise ValueError("unsupported SUITE.lock schema or target")
    if row("rust-nightly") != [fln["toolchain"]]:
        raise ValueError("FrankenLean toolchain differs from the stack lock")
    lean = package("reference", "leanprover/lean4")
    mathlib = package("corpus", MATHLIB)
    toolchain = (project / "lean-toolchain").read_text().strip()
    if toolchain != "leanprover/lean4:" + lean["tag"]:
        raise ValueError("Lean toolchain differs from the pinned reference")
    lake = tomllib.loads((project / "lakefile.toml").read_text())
    manifest = json.loads((manifest_path or project / "lake-manifest.json").read_text())
    direct = unique(lake["require"], "Lake requirement")
    locked = unique((p for p in manifest["packages"] if p["name"] == "mathlib"), "Mathlib")
    url = "https://github.com/" + MATHLIB
    if (direct["name"] != "mathlib" or direct["git"] != url
            or locked["type"] != "git" or locked["url"] != url or locked["inherited"]
            or direct["rev"] != mathlib["commit"] or locked["rev"] != mathlib["commit"]
            or locked["inputRev"] != mathlib["commit"]):
        raise ValueError("environment-mismatch: Mathlib differs from the pinned corpus")
    return {"lean": toolchain, "lean_commit": lean["commit"], "mathlib": mathlib["commit"],
            "franken_lean": commit(fln["git_rev"])}


def read_pins(manifest_path=None):
    stack = tomllib.loads((ROOT / "franken-stack.lock").read_text())
    fln = unique((r for r in stack["foundation"] if r["id"] == "FD-FLN"), "FD-FLN")
    rev = commit(fln["git_rev"])
    suite = subprocess.check_output(
        ["git", "-C", ROOT / fln["path"], "show", f"{rev}:SUITE.lock"], text=True, timeout=30
    )
    return check_pins(LEAN, fln, suite, manifest_path)


def inspect_compiled(compiled, module):
    path = compiled / "commands" / f"inspect-{module}.json"
    event = json.loads(path.read_text())
    checker.require(event, exit=0)
    return json.loads(event["stdout"])


def authorize_closure(calls, fln, compiled, module, whitelist):
    theorem = "frob_trivial" if module == TRIVIAL else "gear_power_balance"
    info = inspect_compiled(compiled, module)
    checker.link_closure(info, compiled, module)
    trust = calls.report("trust-" + module, [fln, "why-trusts", "--json", "--max-bytes",
                        MAX_BYTES, "--max-nodes", "1000000", theorem, compiled / module])
    checker.authorize_seal(info, trust, module, theorem, whitelist)
    return info


def verify_command(binary, capsule, calls):
    ldd = calls.run("runtime", ["ldd", binary])
    return checker.isolated_verifier(binary, capsule, MAX_BYTES,
                                     checker.runtime_libraries(ldd["stdout"]))


def verify_environment(mathlib, manifest):
    package = unique((r for r in manifest["packages"] if r["name"] == "mathlib"), "Mathlib")
    if package["rev"] != mathlib:
        raise ValueError("environment-mismatch")


def environment_control(mathlib, directory, replacement):
    manifest = json.loads((LEAN / "lake-manifest.json").read_text())
    verify_environment(mathlib, manifest)
    for row in manifest["packages"]:
        if row["name"] == "mathlib":
            row["rev"] = commit(replacement)
    changed = directory / "lake-manifest.json"
    write_json(changed, manifest)
    try:
        verify_environment(mathlib, json.loads(changed.read_text()))
    except ValueError as error:
        if str(error) == "environment-mismatch":
            return str(error)
        raise
    raise ValueError("altered Mathlib pin passed")


def check_transfer(compiled, compiler):
    if set(compiler["roots"]) != {TRIVIAL, PORT, *TWINS}:
        raise ValueError("incomplete compiled theorem set")
    for mod, digest in compiler["roots"].items():
        if checker.sha256(compiled / "artifacts" / olean(mod)) != digest:
            raise ValueError(f"compiled root changed in transit: {mod}")
    if compiler["mutant"] != checker.sha256(compiled / "port_twin_tampered.olean"):
        raise ValueError("changed sign mutation in transit")


def measure(gate, compiled, run):
    linux()
    pins = read_pins()
    whitelist = check_whitelist(LEAN)
    compiler = json.loads((compiled / "compiler.json").read_text())
    checker.check_compiler(compiler, LEAN, pins)
    check_transfer(compiled, compiler)
    directory = run / gate
    calls = Commands(directory, 2700)
    binary = run / "fln"
    binary_hash = checker.sha256(binary)
    checker.check_identity(calls.report("identity", [binary, "identity", "--json"]), pins)
    trivial = gate == "INT-FLN-01"
    module = TRIVIAL if trivial else PORT
    stem = "trivial" if trivial else "port"
    closure = compiled / module
    theorem = closure / olean(module)
    capsule = run / (stem + ".flncap")
    info = authorize_closure(calls, binary, compiled, module, whitelist)
    check = [binary, "check-olean", "--json", "--policy", "release", "--max-bytes", MAX_BYTES]
    event = calls.run("check", [*check, "--receipts", directory / "modules.ndjson", closure],
                      measure=True)
    coverage = checker.checked_closure(json.loads(event["stdout"]), len(info["closure"]))
    print(f"{gate}: {coverage}, wall_ms={event['wall_ms']}, peak_rss_kib={event['peak_rss_kib']}",
          file=sys.stderr)
    seal = [binary, "seal-capsule", "--json", "--max-bytes", MAX_BYTES, "--output"]
    first = calls.report("seal", [*seal, capsule, closure])
    sealed = checker.sealed_capsule(first, coverage, capsule.stat().st_size)
    second = directory / "resealed.flncap"
    repeated = calls.report("reseal", [*seal, second, closure])
    checker.require(repeated, **sealed)
    if checker.sha256(capsule) != checker.sha256(second):
        raise ValueError(f"nondeterministic seal for {module}")
    verification = verify_command(binary, capsule, calls)
    checker.verified_capsule(calls.report("verify", verification), sealed)
    fixture = tomllib.loads((LEAN / "tests/admission/admission_plants.toml").read_text())
    controls = {}
    if trivial:
        bad = directory / "flipped.flncap"
        shutil.copyfile(theorem, directory / "Trivial.olean")
        checker.flip_payload(capsule, theorem, bad, fixture["payload_xor"])
        bad_command = [str(bad) if arg == str(capsule) else arg for arg in verification]
        controls["payload"] = checker.rejected_payload(
            calls.report("payload", bad_command, rejection=True))
    else:
        for twin, expected in TWINS.items():
            try:
                authorize_closure(calls, binary, compiled, twin, whitelist)
            except checker.PolicyRejected as refusal:
                if str(refusal) != expected:
                    raise
                controls[twin.rsplit(".", 1)[1]] = str(refusal)
            else:
                raise ValueError(f"sealing authorized for the wrong-sign twin {twin}")
        # Reuse the byte-identical imports, replacing only the theorem's root module.
        mutant = compiled / "port-wrong-sign"
        shutil.copytree(closure, mutant, copy_function=os.link,
                        ignore=lambda path, names: [theorem.name] if Path(path) == theorem.parent else [])
        shutil.copyfile(compiled / "port_twin_tampered.olean", mutant / olean(PORT))
        if checker.sha256(theorem) == checker.sha256(mutant / olean(PORT)):
            raise ValueError("wrong-sign module is unchanged")
        controls["tampered"] = checker.rejected_type(
            calls.report("tampered", [*check, mutant], rejection=True))
        controls["environment"] = environment_control(
            pins["mathlib"], directory, fixture["other_mathlib"])
        wrong = fixture["wrong_sign"]
        power = 2 * wrong["r"] * wrong["e2"] * wrong["f1"]
        if power == 0 or power != wrong["power"]:
            raise ValueError("wrong-sign counterexample did not falsify the claim")

    if binary_hash != checker.sha256(binary):
        raise ValueError("fln changed during the run")
    summary = records.summarize(directory, pins, binary_hash, capsule, theorem, info, controls,
                                compiler["host"])
    write_json(directory / "summary.json", summary)
    return records.proof_evidence(summary, calls.events)


def peer(directory, primary, binary_hash):
    """Replay the transported files on a second host with no access to the compiler outputs."""
    linux()
    host = platform.node()
    if not host or host == primary:
        raise ValueError("second Linux host must differ from the measuring host")
    binary = LEAN / "fln"
    if not hmac.compare_digest(checker.sha256(binary), checker.digest(binary_hash)):
        raise ValueError("different fln binary on the second host")
    calls = Commands(directory, 1400)
    runtime = calls.run("runtime", ["ldd", binary])
    libraries = checker.runtime_libraries(runtime["stdout"])
    hashes = {}
    for name in ("trivial", "port", "flipped"):
        capsule = LEAN / f"{name}.flncap"
        hashes[name] = checker.sha256(capsule)
        argv = checker.isolated_verifier(binary, capsule, MAX_BYTES, libraries)
        result = calls.report(name, argv, rejection=name == "flipped")
        if name == "flipped":
            checker.rejected_payload(result)
        else:
            checker.require(result, status="declarations_verified")
    if not hmac.compare_digest(checker.sha256(binary), binary_hash):
        raise ValueError("fln changed during the second verification")
    comparison = {"host": host, "primary": primary, "binary_hash": binary_hash, "capsules": hashes}
    write_json(directory / "peer.json", comparison)
    return comparison


def prepare_input(run, gate):
    summary = json.loads((run / gate / "summary.json").read_text())
    checker.require(summary, gate=gate, host=platform.node())
    request = records.writer_input(run, summary)
    write_json(run / gate / "input.json", request)
    return records.validate(run, gate, read_pins(), check_whitelist(LEAN))


def replay(run, gate):
    """The N33a-07 writer runs this command itself before admitting a measurement."""
    linux()
    pins = read_pins()
    summary = records.validate(run, gate, pins, check_whitelist(LEAN))
    verify_environment(summary["pins"]["mathlib"], json.loads((LEAN / "lake-manifest.json").read_text()))
    binary = run / "fln"
    capsule = run / summary["capsule"]
    libraries = checker.runtime_libraries(subprocess.check_output(["ldd", binary], text=True, timeout=30))
    argv = checker.isolated_verifier(binary, capsule, MAX_BYTES, libraries)
    verified = json.loads(subprocess.check_output(argv, text=True, timeout=1500))
    checker.verified_capsule(verified, summary["sealed"])
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    pins = actions.add_parser("pins")
    pins.add_argument("--manifest", type=Path, help="check a candidate manifest against SUITE.lock")
    build = actions.add_parser("compile")
    build.add_argument("dest", type=Path)
    build.add_argument("pins", type=json.loads)
    compare = actions.add_parser("peer")
    compare.add_argument("dest", type=Path)
    compare.add_argument("primary")
    compare.add_argument("binary_hash")
    for action in ("measure", "prepare", "replay", "validate", "control"):
        command = actions.add_parser(action)
        command.add_argument("gate", choices=records.CONTROLS)
        command.add_argument("run", type=Path)
        if action == "measure":
            command.add_argument("compiled", type=Path)
        if action == "control":
            command.add_argument("control")
    args = parser.parse_args()
    if args.action == "pins":
        result = read_pins(args.manifest)
    elif args.action == "compile":
        compile_lean(args.dest.resolve(), args.pins)
        return
    elif args.action == "peer":
        result = peer(args.dest.resolve(), args.primary, args.binary_hash)
    elif args.action == "measure":
        result = measure(args.gate, args.compiled.resolve(), args.run.resolve())
    elif args.action == "prepare":
        result = prepare_input(args.run.resolve(), args.gate)
    elif args.action == "replay":
        result = replay(args.run.resolve(), args.gate)
    elif args.action == "control":
        key = unique((key for key, (code, _) in records.CONTROLS[args.gate].items()
                      if code == args.control), "control")
        print(records.control_reason(args.run / args.gate, key, check_whitelist(LEAN)))
        return
    else:
        result = records.validate(args.run.resolve(), args.gate, read_pins(), check_whitelist(LEAN))
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        sys.exit(f"lean admission: {error}")
