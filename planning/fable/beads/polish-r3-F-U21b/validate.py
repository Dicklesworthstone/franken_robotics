import json, re, sys, pathlib

root = pathlib.Path(__file__).resolve().parent.parent
LIST_FIELDS = ["labels", "deps", "needs", "related", "gates", "plan_refs"]
SECTIONS = ["## Background", "## Scope", "## Technical approach", "## Acceptance criteria",
            "## Test plan", "## Considerations", "## References"]
bad = 0
for p in sorted((root / "defs" / "U21b").glob("*.md")):
    if p.name == "coverage.md":
        continue
    t = p.read_text()
    m = re.match(r"^---\n(.*?)\n---\n", t, re.S)
    if not m:
        print(p.name, "no front matter"); bad += 1; continue
    fm = {}
    for line in m.group(1).splitlines():
        k, _, v = line.partition(":")
        fm[k.strip()] = v.strip()
    for f in LIST_FIELDS:
        try:
            v = json.loads(fm[f])
            assert isinstance(v, list)
        except Exception as e:
            print(p.name, "bad list", f, e); bad += 1
    if fm.get("key", "").strip('"') != p.stem:
        print(p.name, "key mismatch"); bad += 1
    body = t[m.end():]
    pos = -1
    for s in SECTIONS:
        i = body.find("\n" + s + "\n") if not body.startswith(s + "\n") else 0
        if i < 0 or i < pos:
            print(p.name, "section missing or out of order:", s); bad += 1
        pos = max(pos, i)
    for sub in ["### Unit tests", "### End-to-end script and logging", "### Known answers and negative controls"]:
        if sub not in body:
            print(p.name, "missing", sub); bad += 1
try:
    json.loads((root / "polish" / "round-3" / "out" / "F-U21b.json").read_text())
except Exception as e:
    print("result json invalid", e); bad += 1
print("problems:", bad)
