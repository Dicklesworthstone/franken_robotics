"""Produce inputs to N33a-07. Only its writer can create an admission record."""

import hashlib
import json
import platform
import tomllib
from pathlib import Path

import checker

LEAN = Path(__file__).resolve().parents[1]
ROOT = LEAN.parent
CONTROLS = {
    "INT-FLN-01": {"payload": ("NC-2693", "transport: byte-flipped payload")},
    "INT-FLN-02": {
        "PortTwinSorry": ("NC-2694", "policy: sorry"),
        "PortTwinAxiom": ("NC-2695", "policy: axiom"),
        "tampered": ("NC-2696", "kernel: type mismatch"),
        "PortTwinNativeDecide": ("NC-2697", "policy: native_decide"),
        "environment": ("NC-2698", "environment-mismatch"),
    },
}
LIMITS = {
    "peak_rss_kib": ("KiB", "<=", 16 * 1024**2),
    "wall_ms": ("ms", "<=", 3_600_000),
    "modules": ("count", ">=", 1),
    "declarations": ("count", ">=", 1),
    "closure_bytes": ("bytes", ">=", 1),
    "blocked": ("count", "==", 0),
}


def compact(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def identity(value):
    return hashlib.sha256(compact(value).encode()).hexdigest()


def command(directory, name, exit_code=0):
    event = json.loads((directory / "commands" / f"{name}.json").read_text())
    checker.require(event, exit=exit_code)
    return event


def report(directory, name, exit_code=0):
    row = command(directory, name, exit_code)
    return json.loads(row["stdout" if exit_code == 0 else "stderr"])


def measured_metrics(directory, modules):
    check = command(directory, "check")
    result = json.loads(check["stdout"])
    coverage = checker.checked_closure(result, len(modules))
    checker.check_module_receipts(directory / "modules.ndjson", modules, result["receipts"])
    metrics = {"wall_ms": check["wall_ms"], "peak_rss_kib": check["peak_rss_kib"],
               "modules": len(modules), "declarations": coverage["declarations_verified"],
               "closure_bytes": result["artifactBytes"], "blocked": len(modules) - result["modulesChecked"]}
    for name, (unit, op, threshold) in LIMITS.items():
        value = metrics[name]
        if (type(value) is not int or value < (0 if name == "blocked" else 1)
                or (op == "<=" and value > threshold) or (op == "==" and value != threshold)):
            raise ValueError(f"{name} outside envelope: {value} {unit}")
    return metrics, coverage


def summarize(directory, pins, binary_hash, capsule, theorem, info, controls, compiler_host):
    modules = [item["module"] for item in info["closure"]]
    metrics, coverage = measured_metrics(directory, modules)
    sealed = checker.sealed_capsule(report(directory, "seal"), coverage, capsule.stat().st_size)
    checker.verified_capsule(report(directory, "verify"), sealed)
    expected = {key: reason for key, (_, reason) in CONTROLS[directory.name].items()}
    if controls != expected:
        raise ValueError(f"missing or unexpected control: {controls!r}")
    environment = {**pins, "binary_hash": binary_hash, "olean_sha256": checker.sha256(theorem),
                   "manifest_sha256": checker.sha256(LEAN / "lake-manifest.json"),
                   "logical_root": sealed["result_logical_root"]}
    return {
        "gate": directory.name, "theorem": info["theorem"], "pins": pins, "binary_hash": binary_hash,
        "host": platform.node(), "compiler_host": compiler_host, "metrics": metrics,
        "axioms": sorted(info["axioms"]), "controls": controls, "sealed": sealed,
        "capsule": capsule.name, "capsule_sha256": checker.sha256(capsule),
        "environment": environment, "environment_sha256": identity(environment),
        "modules_sha256": checker.sha256(directory / "modules.ndjson"),
        "receipt_chain": report(directory, "check")["receipts"]["chain"], "proof_class": "Proved",
    }


def proof_evidence(summary, events):
    """Attach compact checker invocations to the STD-E2E command event."""
    verified, = (event for event in events if event["stage"] == "verify")
    checker.require(verified, exit=0)
    checker.require(summary, proof_class="Proved")
    return {
        **summary, "schema": "frob.e2e.evidence/1", "ok": verified["exit"] == 0,
        "evidence": {
            "claims": ["proof"], "class": summary["proof_class"], "theorem": summary["theorem"],
            "trusted_base": ["FrankenLean kernel", "stock Lean compiler"],
            "identities": {"checker": "fln", "pins": summary["pins"],
                           "binary_hash": summary["binary_hash"], "capsule_sha256": summary["capsule_sha256"],
                           "environment_sha256": summary["environment_sha256"]},
            "host": summary["host"], "axioms": summary["axioms"], "coverage": summary["metrics"],
            "commands": events,
        },
    }


def check_verification(directory, stage, binary, capsule, max_bytes):
    runtime = command(directory, "runtime")
    checker.require(runtime, argv=["ldd", str(binary)])
    argv = checker.isolated_verifier(binary, capsule, max_bytes,
                                     checker.runtime_libraries(runtime["stdout"]))
    rejection = stage in ("flipped", "payload")
    event = command(directory, stage, 1 if rejection else 0)
    checker.require(event, argv=argv)
    return json.loads(event["stderr" if rejection else "stdout"])


def check_peer(run, summary):
    directory = run / "peer"
    peer = json.loads((directory / "peer.json").read_text())
    checker.require(peer, primary=summary["host"], binary_hash=summary["binary_hash"])
    if not peer["host"] or peer["host"] == peer["primary"]:
        raise ValueError("missing distinct verification host")
    name = Path(summary["capsule"]).stem
    checker.require(peer["capsules"], **{name: summary["capsule_sha256"]})
    binary = Path(command(directory, "runtime")["argv"][1])
    if not binary.is_absolute() or binary.name != "fln":
        raise ValueError("invalid peer checker")
    result = check_verification(directory, name, binary, binary.parent / summary["capsule"],
                                checker.MAX_BYTES)
    checker.verified_capsule(result, summary["sealed"])
    if name == "trivial":
        checker.require(peer["capsules"], flipped=checker.sha256(run / "INT-FLN-01/flipped.flncap"))
        checker.rejected_payload(check_verification(
            directory, "flipped", binary, binary.parent / "flipped.flncap", checker.MAX_BYTES))
    return peer["host"]


def writer_input(run, summary):
    gate = summary["gate"]
    folder = run.relative_to(ROOT) / gate
    facts = []

    def fact(name, path, value):
        facts.append({"fact": name, "path": str(path),
                      "value": value if isinstance(value, str) else compact(value)})

    for key in ("lean", "lean_commit", "mathlib", "franken_lean"):
        fact(key, "lean/tools/pins.sh", summary["pins"][key])
    compiler = run / "compiler/compiler.json"
    fact("compiler_sha256", compiler.relative_to(ROOT), checker.sha256(compiler))
    for key in ("host", "compiler_host", "theorem", "axioms", "capsule_sha256", "sealed",
                "environment", "environment_sha256", "modules_sha256", "receipt_chain", "proof_class"):
        fact(key, folder / "summary.json", summary[key])
    for key, reason in summary["controls"].items():
        fact("control." + CONTROLS[gate][key][0], folder / "summary.json", reason)
    fact("peer_host", folder.parent / "peer/peer.json", check_peer(run, summary))
    for source in (gate, "compiler", "peer"):
        for path in sorted((run / source / "commands").glob("*.json")):
            event = json.loads(path.read_text())
            # Full outputs live alongside the capsule. Bind both streams and the exact command.
            fact(f"command.{source}.{path.stem}", path.relative_to(ROOT),
                 {"argv": event["argv"], "exit": event["exit"], "wall_ms": event["wall_ms"],
                  "output_sha256": checker.sha256(path)})
    return {
        "foundation": "FD-FLN",
        "covers": {"crates": [], "groups": [], "tool": {
            "name": "fln", "rev": summary["pins"]["franken_lean"], "binary_hash": summary["binary_hash"]}},
        "command": ["python3", "-B", "lean/tools/admission.py", "replay", gate, str(run.relative_to(ROOT))],
        "controls": [{"id": code, "caught": summary["controls"].get(key) == expected}
                     for key, (code, expected) in CONTROLS[gate].items()],
        "measured": [{"name": name, "unit": unit, "value": summary["metrics"][name],
                      "relation": relation, "threshold": bound}
                     for name, (unit, relation, bound) in LIMITS.items()],
        "facts_reread": facts,
        "host": {"class": "trj", "fingerprint": identity(summary["host"])},
    }


def control_reason(directory, key, whitelist):
    """Read the planted run, independently of its claimed outcome in input.json."""
    if key == "payload":
        theorem = directory / "Trivial.olean"
        environment = json.loads((directory / "summary.json").read_text())["environment"]
        checker.require(environment, olean_sha256=checker.sha256(theorem))
        fixture = tomllib.loads((LEAN / "tests/admission/admission_plants.toml").read_text())
        expected, _ = checker.changed_payload(directory.parent / "trivial.flncap", theorem,
                                               fixture["payload_xor"])
        damaged = directory / "flipped.flncap"
        if damaged.read_bytes() != expected:
            raise ValueError("incorrect payload mutation")
        return checker.rejected_payload(check_verification(
            directory, key, directory.parent / "fln", damaged, checker.MAX_BYTES))
    if key == "tampered":
        return checker.rejected_type(report(directory, "tampered", 1))
    if key == "environment":
        changed = json.loads((directory / "lake-manifest.json").read_text())
        mathlib, = [row["rev"] for row in changed["packages"] if row["name"] == "mathlib"]
        environment = json.loads((directory / "summary.json").read_text())["environment"]
        if mathlib != environment["mathlib"]:
            return "environment-mismatch"
        return None
    twin = "tests.admission." + key
    trust = report(directory, "trust-" + twin)
    theorem = "gear_power_balance"
    if key == "PortTwinAxiom" and "wrong_sign" not in trust["axioms"]:
        raise ValueError("missing planted axiom")
    stock = report(directory.parent / "compiler", "inspect-" + twin)
    try:
        checker.authorize_seal(stock, trust, twin, theorem, whitelist)
    except checker.PolicyRejected as refusal:
        return str(refusal)
    return None


def validate(run, gate, pins, whitelist):
    """Re-read the checker outputs. A summary or a list of caught booleans alone is insufficient."""
    directory = run / gate
    summary = json.loads((directory / "summary.json").read_text())
    checker.require(summary, gate=gate, pins=pins, binary_hash=checker.sha256(run / "fln"),
                    proof_class="Proved", environment_sha256=identity(summary["environment"]))
    checker.require(summary["environment"], **pins, binary_hash=summary["binary_hash"],
                    manifest_sha256=checker.sha256(LEAN / "lake-manifest.json"),
                    logical_root=summary["sealed"]["result_logical_root"])
    checker.check_identity(report(directory, "identity"), pins)
    trivial = gate == "INT-FLN-01"
    module = "Frob.Admission.Trivial" if trivial else "Frob.Admission.Port"
    theorem = "frob_trivial" if trivial else "gear_power_balance"
    compiler = json.loads((run / "compiler/compiler.json").read_text())
    checker.check_compiler(compiler, LEAN, pins)
    checker.require(summary, compiler_host=compiler["host"])
    checker.require(summary["environment"], olean_sha256=checker.digest(compiler["roots"][module]))
    capsule = run / ("trivial.flncap" if trivial else "port.flncap")
    checker.require(summary, theorem=theorem, capsule=capsule.name, capsule_sha256=checker.sha256(capsule),
                    modules_sha256=checker.sha256(directory / "modules.ndjson"))
    if checker.sha256(directory / "resealed.flncap") != summary["capsule_sha256"]:
        raise ValueError("capsule differs from its reseal")
    info = report(run / "compiler", "inspect-" + module)
    checker.require(summary, axioms=sorted(info["axioms"]))
    checker.authorize_seal(info, report(directory, "trust-" + module), module, theorem, whitelist)
    modules = [row["module"] for row in info["closure"]]
    if module not in modules:
        raise ValueError(f"closure omits {module}")
    metrics, coverage = measured_metrics(directory, modules)
    checker.require(summary, metrics=metrics, receipt_chain=report(directory, "check")["receipts"]["chain"],
                    controls={key: pair[1] for key, pair in CONTROLS[gate].items()})
    sealed = checker.sealed_capsule(report(directory, "seal"), coverage, capsule.stat().st_size)
    checker.require(summary, sealed=sealed)
    checker.require(report(directory, "reseal"), **sealed)
    checker.sealed_capsule(report(directory, "reseal"), coverage, capsule.stat().st_size)
    verification = check_verification(directory, "verify", run / "fln", capsule, checker.MAX_BYTES)
    checker.verified_capsule(verification, sealed)
    for key, (_, expected) in CONTROLS[gate].items():
        reason = control_reason(directory, key, whitelist)
        if reason != expected:
            raise ValueError(f"{key} expected {expected}, observed {reason}")
    if json.loads((directory / "input.json").read_text()) != writer_input(run, summary):
        raise ValueError("admission input differs from the checker run")
    return summary
