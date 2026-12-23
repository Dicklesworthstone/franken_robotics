"""The small proof profile on top of the pinned fln CLI protocols."""

import hashlib
import json
import os
import re
import shutil
from pathlib import Path

MAX_BYTES = str(2 * 1024**3)


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require(row, **expected):
    for key, value in expected.items():
        if type(row.get(key)) is not type(value) or row[key] != value:
            raise ValueError(f"{key}: expected {value!r}, got {row.get(key)!r}")


def digest(value):
    if not re.fullmatch("[0-9a-f]{64}", value):
        raise ValueError("missing or malformed digest")
    return value


def check_identity(identity, pins):
    require(identity, schema="fln.identity/1")
    require(identity["reference"], tag=pins["lean"].split(":")[1], commit=pins["lean_commit"])
    require(identity["corpus"], commit=pins["mathlib"])


def compiler_inputs(project):
    """Identify source bytes independently of the paths of the two checkouts."""
    files = [project / name for name in ("lakefile.toml", "lake-manifest.json", "lean-toolchain",
                                         "Frob.lean", "tools/Inspect.lean")]
    files.extend((project / "Frob").rglob("*.lean"))
    files.extend((project / "tests/admission").glob("PortTwin*.lean"))
    return {str(path.relative_to(project)): sha256(path) for path in sorted(files)}


def check_compiler(compiler, project, pins):
    inputs = compiler_inputs(project)
    require(compiler, pins=pins, manifest_sha256=inputs["lake-manifest.json"], sources=inputs)
    if not compiler["host"]:
        raise ValueError("missing compiler host")


def module_parts(info, module):
    """Resolve only module-relative paths. Worker paths are not valid on the checking host."""
    names = set()
    for row in info["closure"]:
        name = row["module"]
        parts = name.split(".")
        if name in names or not all(part.isidentifier() for part in parts):
            raise ValueError(f"invalid or duplicate module {name}")
        names.add(name)
        src = Path(row["path"])
        relative = Path(*parts).with_suffix(".olean")
        if src.parts[-len(relative.parts):] != relative.parts:
            raise ValueError(f"module path mismatch for {name}: {src}")
        if type(row["split"]) is not bool:
            raise ValueError(f"invalid part flag for {name}")
        yield name, src, relative, ("", ".server", ".private") if row["split"] else ("",)
    if module not in names:
        raise ValueError(f"closure omits {module}")


def copy_closure(info, directory, module, expected_olean, seen, *, project=None):
    """Send shared imports once, refusing two resolutions of the same module."""
    for name, src, relative, suffixes in module_parts(info, module):
        # findOLean can report a relative Lake search path. Its process ran
        # in the Lean project, while this Python process may be at the repo root.
        if not src.is_absolute():
            if project is None:
                raise ValueError(f"missing Lake project for relative artifact {src}")
            src = project / src
        if name == module and not src.samefile(expected_olean):
            raise ValueError(f"unexpected artifact for {name}")
        identity = (src.resolve(strict=True), suffixes)
        if name in seen:
            if identity != seen[name]:
                raise ValueError(f"conflicting module resolution for {name}")
            continue
        dest = directory / relative
        dest.parent.mkdir(parents=True, exist_ok=True)
        for suffix in suffixes:
            shutil.copyfile(str(src) + suffix, str(dest) + suffix)
        seen[name] = identity
    return len(info["closure"])


def link_closure(info, compiled, module):
    """Give fln a fresh tree with exactly the transitive imports of this module."""
    directory = compiled / module
    directory.mkdir()
    for _, _, relative, suffixes in module_parts(info, module):
        dest = directory / relative
        dest.parent.mkdir(parents=True, exist_ok=True)
        for suffix in suffixes:
            os.link(str(compiled / "artifacts" / relative) + suffix, str(dest) + suffix)


class PolicyRejected(ValueError):
    """A well-formed proof whose actual dependencies prohibit sealing it."""


def authorize_seal(info, trust, module, theorem, whitelist):
    """A kernel can accept theorems relative to extra axioms. Seal only this profile."""
    require(info, theorem=theorem)
    require(trust, schema="fln.why-trusts/1", target=theorem, module=module,
            kind="theorem", truncated=False, unresolvedTotal=0)
    if (type(trust["visited"]) is not int or trust["visited"] <= 0
            or sorted(info["axioms"]) != sorted(trust["axioms"])):
        raise ValueError(f"incomplete or conflicting axiom lists for {theorem}")
    extra = set(trust["axioms"]) - set(whitelist)
    if not extra:
        return
    if extra == {"sorryAx"}:
        raise PolicyRejected("policy: sorry")
    if all("._native.native_decide.ax" in name or name in ("Lean.ofReduceBool", "Lean.trustCompiler")
           for name in extra):
        raise PolicyRejected("policy: native_decide")
    raise PolicyRejected("policy: axiom")


def checked_closure(report, modules):
    require(report, schema="fln.check-olean/1", outcome="complete", authority=True,
            trust="recheck", policy="release", attestable=True, g1Eligible=True,
            scope="closed-module-set-declarations", dependencyOrderDerived=True,
            modulesChecked=modules)
    declarations = report["declarationsChecked"]
    if type(declarations) is not int or declarations <= 0 or modules <= 0:
        raise ValueError("empty declaration check")
    receipts = report["receipts"]
    require(receipts, policy="release", attestable=True, g1Eligible=True,
            moduleRows=modules, declarationsChecked=declarations)
    digest(receipts["chain"])
    return {"modules_verified": modules, "declarations_verified": declarations,
            "base_logical_root": digest(report["baseLogicalRoot"]),
            "result_logical_root": digest(report["resultLogicalRoot"])}


def check_module_receipts(path, modules, receipts):
    """Compare the independent checker's module rows with stock Lean's import graph."""
    pending = set(modules)
    if not pending or len(pending) != len(modules):
        raise ValueError("empty or duplicate closure module")
    previous = "0" * 64
    declarations = 0
    with path.open() as stream:
        for index, line in enumerate(stream):
            row = json.loads(line)
            require(row, schema="fln.check-olean.run-receipt/1", prev=previous,
                    policy="release", attestable=True, g1Eligible=True)
            if index == len(modules):
                require(row, kind="summary", moduleRows=len(modules),
                        declarationsChecked=declarations, chain=receipts["chain"])
                require(receipts, moduleRows=len(modules), declarationsChecked=declarations)
                if stream.readline():
                    raise ValueError("extra module receipts after summary")
                return
            require(row, kind="module")
            name = row["module"]
            if name not in pending:
                raise ValueError(f"unexpected or duplicate checked module: {name}")
            pending.remove(name)
            count = row["declarationsChecked"]
            if type(count) is not int or count < 0:
                raise ValueError("invalid declaration count")
            require(row["checkerPolicy"], policy="release", attestable=True, g1Eligible=True,
                    k1Checked=count, checkerSelected=count, skipped=0)
            digest(row["artifactRoot"])
            declarations += count
            previous = digest(row["rowHash"])
    raise ValueError(f"incomplete closure or missing receipt summary: {sorted(pending)}")


def sealed_capsule(report, coverage, size):
    require(report, schema="fln.seal-capsule/1", outcome="complete", status="sealed",
            verification_method="full_recomputation", bytes=size, **coverage)
    return {**coverage, "bytes": size, "manifest_root": digest(report["manifest_root"]),
            "archive_digest": digest(report["archive_digest"])}


def verified_capsule(report, sealed):
    require(report, schema="fln.verify-capsule/2", outcome="complete",
            status="declarations_verified", verification_method="full_recomputation", **sealed)


def rejected_type(report):
    require(report, schema="fln.check-olean/1", outcome="error", authority=True,
            policy="release", attestable=True, **{"class": "kernel-rejection"})
    if not re.search(r"\b(?:Definition|Body)?TypeMismatch\b|type mismatch", report["detail"]):
        raise ValueError(f"expected a kernel type mismatch: {report['detail']}")
    return "kernel: type mismatch"


def changed_payload(capsule, theorem, mask):
    # The core-only capsule is small. Locate the actual theorem part in the
    # archive so a magic-byte failure cannot be mistaken for payload rejection.
    payload = theorem.read_bytes()
    data = bytearray(capsule.read_bytes())
    if not payload or data.count(payload) != 1 or type(mask) is not int or not 0 < mask <= 255:
        raise ValueError("cannot uniquely locate theorem payload in trivial capsule")
    index = data.index(payload) + len(payload) // 2
    data[index] ^= mask
    return data, index


def flip_payload(capsule, theorem, dest, mask):
    data, index = changed_payload(capsule, theorem, mask)
    with dest.open("xb") as stream:
        stream.write(data)
    return index


def rejected_payload(report):
    require(report, schema="fln.verify-capsule/2", outcome="error", authority=False,
            **{"class": "transport"})
    if not report["detail"].startswith("capsule transport:"):
        raise ValueError(f"unexpected capsule error: {report['detail']}")
    return "transport: byte-flipped payload"


def runtime_libraries(ldd):
    libraries = []
    for line in ldd.splitlines():
        lib = line.strip().split(" => ")[-1].split(" (")[0]
        if lib.startswith("linux-vdso.so."):
            continue
        if not re.fullmatch(r"/(?:usr/)?lib(?:64)?/(?:x86_64-linux-gnu/)?[-\w.]+\.so(?:\.\d+)*", lib):
            raise ValueError(f"unexpected runtime dependency: {line}")
        libraries.append(lib)
    if not libraries:
        raise ValueError("missing dynamic loader")
    return libraries


def isolated_verifier(binary, capsule, max_bytes, libraries):
    """Fresh mount and network namespaces. No home, cache, toolchain or host PATH."""
    args = [
        "bwrap", "--unshare-user", "--unshare-net", "--unshare-pid", "--die-with-parent",
        "--clearenv",
    ]
    for library in libraries:
        args += ["--ro-bind", library, library]
    return args + [
        "--ro-bind", str(binary), "/fln", "--ro-bind", str(capsule), "/proof.flncap",
        "--chdir", "/", "--", "/fln", "verify-capsule", "--json", "--require-semantic",
        "--max-bytes", str(max_bytes), "/proof.flncap",
    ]
