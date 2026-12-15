"""Capture KA-781 from the pinned external b3sum executable, once per schema."""

# inputs: registries/formats.toml
import argparse
import hashlib
import json
import shutil
import subprocess
import tomllib
from datetime import UTC, datetime
from pathlib import Path

SCRIPT = Path(__file__).resolve()
ROOT = SCRIPT.parents[2]
FORMATS = Path("registries/formats.toml")
CANONICAL = b'{"a":2,"b":1}'
PIN_SHA256 = "ab1178f7be4356a589f60b02c6b01d7c7a267227a67a91aa0479da139a5ffe8c"


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pin", required=True)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    tool = shutil.which("b3sum")
    if not tool:
        parser.error("b3sum is required")
    if sha256(Path(tool).read_bytes()) != PIN_SHA256:
        parser.error("b3sum executable differs from the registered capture pin")
    version = subprocess.check_output([tool, "--version"], text=True, timeout=5).strip()
    print(version)
    if args.pin != "1.8.7" or version != f"b3sum {args.pin}":
        parser.error("KA-781 requires --pin 1.8.7 and b3sum 1.8.7")

    formats = (ROOT / FORMATS).read_bytes()
    schemas = [row["schema"] for row in tomllib.loads(formats.decode())["format"]]
    if len(schemas) != 13 or len(set(schemas)) != 13:
        parser.error("expected thirteen distinct format schemas")
    vectors = []
    for schema in sorted(schemas):
        raw = subprocess.check_output(
            [tool, "--derive-key", schema, "--raw"], input=CANONICAL, timeout=5
        )
        if len(raw) != 32:
            parser.error(f"{schema} returned {len(raw)} bytes")
        vectors.append(f'{json.dumps(schema)} = "{raw.hex()}"')

    mask = "0" * 64
    record = (
        f'''# oracle
kind = "oracle"
oracle = "b3sum"
pin = "{args.pin}"
captured = "{datetime.now(UTC).date()}"
script = {{ path = "{SCRIPT.relative_to(ROOT).as_posix()}", sha256 = "{sha256(SCRIPT.read_bytes())}" }}
inputs = [{{ path = "{FORMATS.as_posix()}", sha256 = "{sha256(formats)}" }}]
units = "32-byte BLAKE3 derive-key digest in lowercase hexadecimal"
tolerance_note = "KA-781 requires exact canonical bytes and exact identity per schema"
bytes_sha256 = "{mask}"
status = "active"

[payload]
tool = "{version}"
executable_sha256 = "{PIN_SHA256}"
canonical = {json.dumps(CANONICAL.decode())}

[payload.digests]
'''
        + "\n".join(vectors)
        + "\n"
    )
    with args.out.open("x", encoding="utf-8", newline="\n") as out:
        out.write(record.replace(mask, sha256(record.encode()), 1))


if __name__ == "__main__":
    main()
