"""RC2-27 input fixtures and single-byte negative control, inside the E2E work directory."""

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from xml.etree import ElementTree as ET


def episode(blob: bytes) -> dict:
    try:
        row = json.loads(blob)
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        raise ValueError("expected a readable episode row before and after mutation") from exc
    if not isinstance(row, dict):
        raise ValueError("the stored episode must be an object")
    return row


def cart(source: Path) -> dict:
    """Give both drives in the checked-in cart the documented 0.3 m/s command."""
    model = ET.parse(source)
    if len(model.findall("actuator/velocity")) != 2 or model.find("keyframe") is not None:
        raise ValueError("expected the two-drive cart-60 fixture without a home pose")
    keys = ET.SubElement(model.getroot(), "keyframe")
    ET.SubElement(keys, "key", name="home", qpos="0 0 0.06 1 0 0 0 0 0 0 0", ctrl="5 5")
    with Path("cart.xml").open("xb") as out:
        model.write(out, encoding="utf-8")
    return {"fixture": "cart-60", "target_rad_s": 5}


def changed_trace(run: str) -> dict:
    """Change one digest byte in a fresh snapshot. Never open the source for writing."""
    dst = Path("altered.db")
    with dst.open("xb"):
        pass
    with closing(sqlite3.connect("file:replay.db?mode=ro", uri=True)) as src:
        with closing(sqlite3.connect(dst)) as out:
            src.backup(out)
            matches = []
            for key, blob in out.execute(
                "SELECT hash,bytes FROM artifacts WHERE kind='frob.ledger.row.v0' AND bytes IS NOT NULL"
            ):
                if not blob.startswith(b'{"chunks":'):
                    continue
                row = episode(blob)
                if row.get("run_id") == run and row.get("episode") == 0 and row.get("world") == 0:
                    matches.append((key, blob, row["chunks"][0]["state_digest"]))
            if len(matches) != 1:
                raise ValueError(f"expected a single stored episode, got {len(matches)}")
            key, original, digest = matches[0]
            tag = b'"state_digest":"'
            index = original.index(tag + digest.encode("ascii")) + len(tag)
            mutated = bytearray(original)
            mutated[index] = ord("1") if mutated[index] == ord("0") else ord("0")
            with out:
                out.execute("UPDATE artifacts SET bytes=? WHERE hash=?", (bytes(mutated), key))
            stored = out.execute("SELECT bytes FROM artifacts WHERE hash=?", (key,)).fetchone()[0]
            delta = sum(x != y for x, y in zip(original, stored, strict=True))
            if delta != 1 or episode(stored)["chunks"][0]["state_digest"] == digest:
                raise ValueError("the trace mutation was not installed")
            return {"run": run, "chunk": 0, "bytes_changed": delta}


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("cart", "changed-trace"):
        raise SystemExit("expected cart <fixture> or changed-trace <run>")
    result = cart(Path(sys.argv[2])) if sys.argv[1] == "cart" else changed_trace(sys.argv[2])
    print(json.dumps(result, sort_keys=True))
