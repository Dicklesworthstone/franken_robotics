"""Offline checks for the M0 first run in README.md. Never builds or changes a checkout."""

import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
import unittest
from fractions import Fraction
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DISCOVER = "frob capabilities --json"
G1 = "frob sim run g1 --tier referee --seconds 2 --key first-g1 --json"


def registry(path):
    with (ROOT / path).open("rb") as source:
        return tomllib.load(source)


def gate_cells(gate):
    if gate["kind"] == "kill":
        return None
    # Same milestone precedence as render_non_kill_row_cells, last entry breaks ties.
    parts = gate.get("part", [])
    part = max(reversed(parts), key=lambda p: int(p["milestone"][1:]), default={})
    status = part.get("status", "not-run")
    total = len(gate["controls"])
    caught = part.get("controls_caught", total if status == "pass" else 0)
    if not 0 <= caught <= total or (status == "pass" and (not total or caught != total)):
        raise ValueError(f"{gate['id']} invalid control coverage {caught}/{total} for {status}")
    controls = f"{caught} of {total} caught" if total else "**none registered**"
    return ("open" if status == "not-run" else status), controls


def pooled(a, b, c, cap):
    if not a or len(a) != len(b) or len(a) != len(c):
        raise ValueError("expected the same nonempty set of pairs for all arms")

    def total(times):
        return sum(cap if t is None else min(t, cap) for t in times)

    return min(total(b), total(c)), total(a)


def region(readme, name):
    start, end = (f"<!-- {name}:{mark} -->" for mark in ("begin", "end"))
    if readme.count(start) != 1 or readme.count(end) != 1:
        raise ValueError(f"expected one {name} region")
    return readme.split(start)[1].split(end)[0]


def workspace_metadata(root=ROOT):
    raw = subprocess.check_output(
        [
            "cargo",
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
            "--manifest-path",
            str(root / "Cargo.toml"),
        ],
        cwd=root,
        text=True,
        timeout=30,
    )
    meta = json.loads(raw)
    ws_ids = set(meta["workspace_members"])
    return {pkg["name"]: pkg for pkg in meta["packages"] if pkg["id"] in ws_ids}


def reachability_closure(pkgs, root_name, root_features):
    if root_name not in pkgs:
        return set()
    enabled = {
        root_name: {
            feat
            for feat in root_features
            if feat != "default" or "default" in pkgs[root_name].get("features", {})
        }
    }
    changed = True
    while changed:
        changed = False
        for name in list(enabled):
            pkg = pkgs[name]
            feats = set(enabled[name])
            work = list(feats)
            dep_act = {}
            while work:
                feat = work.pop()
                for item in pkg.get("features", {}).get(feat, []):
                    if item.startswith("dep:"):
                        dep_act.setdefault(item[4:], [False, set()])[0] = True
                    elif "/" in item:
                        lhs, rhs = item.split("/", 1)
                        weak = lhs.endswith("?")
                        dep_key = lhs[:-1] if weak else lhs
                        entry = dep_act.setdefault(dep_key, [False, set()])
                        if not weak:
                            entry[0] = True
                        entry[1].add(rhs)
                    elif item in pkg.get("features", {}):
                        if item not in feats:
                            feats.add(item)
                            work.append(item)
                    else:
                        dep_act.setdefault(item, [False, set()])[0] = True
            if feats != enabled[name]:
                enabled[name] = feats
                changed = True
            for dep in pkg["dependencies"]:
                if dep.get("kind") is not None or dep["name"] not in pkgs:
                    continue
                dep_key = dep.get("rename") or dep["name"]
                opt_act, extra_feats = dep_act.get(dep_key, (False, set()))
                if dep.get("optional") and not opt_act:
                    continue
                newly_added = dep["name"] not in enabled
                child_feats = enabled.setdefault(dep["name"], set())
                before = len(child_feats)
                if dep.get("uses_default_features", True) and "default" in pkgs[dep["name"]].get("features", {}):
                    child_feats.add("default")
                child_feats.update(dep.get("features", []))
                child_feats.update(extra_feats)
                if newly_added or len(child_feats) != before:
                    changed = True
    return set(enabled)


def expected_crate_rows(pkgs):
    def_cli = reachability_closure(pkgs, "frob-cli", ["default"])
    ref_cli = (
        reachability_closure(pkgs, "frob-cli", ["default", "referee"])
        if "frob-cli" in pkgs and "referee" in pkgs["frob-cli"].get("features", {})
        else set()
    )
    def_mcp = reachability_closure(pkgs, "frob-mcp", ["default"])
    ref_mcp = (
        reachability_closure(pkgs, "frob-mcp", ["default", "referee"])
        if "frob-mcp" in pkgs and "referee" in pkgs["frob-mcp"].get("features", {})
        else set()
    )
    expected = {}
    for name, pkg in sorted(pkgs.items()):
        bins = sorted(t["name"] for t in pkg.get("targets", []) if "bin" in t.get("kind", []))
        in_dc, in_rc, in_dm, in_rm = name in def_cli, name in ref_cli, name in def_mcp, name in ref_mcp
        if in_dc or in_rc or in_dm or in_rm:
            via = []
            if in_dc:
                via.append("frob")
            if in_dm:
                via.append("frob-mcp")
            if not in_dc and in_rc:
                via.append("frob --features referee")
            if not in_dm and in_rm:
                via.append("frob-mcp --features referee")
            level = "runs from frob"
        elif name in ("xtask", "frob-conformance") or bins:
            via = bins
            level = "registry and tooling"
        else:
            via = []
            level = "library with tests, not reachable yet"
        reached_cell = ", ".join(f"`{s}`" for s in via) if via else "—"
        expected[name] = (level, reached_cell)
    return expected


def check_crate_table(readme, root=ROOT, log_rows=True):
    """Compare README's generated crate table with `cargo metadata` and log each row."""
    block = region(readme, "crates")
    pkgs = workspace_metadata(root)
    expected = expected_crate_rows(pkgs)

    parsed_rows = [
        [cell.strip() for cell in line.split("|")[1:-1]]
        for line in block.splitlines()
        if line.startswith("|")
    ]
    if len(parsed_rows) < 2 or parsed_rows[0] != ["Crate", "Level", "Reached by", "Linked verbs"]:
        raise ValueError("README crates block missing expected header row")

    seen = {}
    default_verbs = []
    referee_verbs = []
    for row in parsed_rows[2:]:
        if len(row) != 4 or not (row[0].startswith("`") and row[0].endswith("`")):
            raise ValueError(f"malformed crate status row: {row!r}")
        name = row[0][1:-1]
        if name in seen:
            raise ValueError(f"duplicate crate row in README: {name}")
        seen[name] = (row[1], row[2], row[3])
        if row[3] != "—":
            for item in [part.strip() for part in row[3].split(",")]:
                match = re.fullmatch(r"`([^`]+)`( \(referee\))?", item)
                if not match:
                    raise ValueError(f"malformed linked verb cell for {name}: {row[3]!r}")
                verb_name, is_ref = match.group(1), bool(match.group(2))
                referee_verbs.append(verb_name)
                if not is_ref:
                    default_verbs.append(verb_name)

    missing = sorted(set(expected) - set(seen))
    extra = sorted(set(seen) - set(expected))
    if missing or extra:
        raise ValueError(f"README crates table membership drift: missing={missing} extra={extra}")

    for name, (exp_level, exp_reached) in sorted(expected.items()):
        obs_level, obs_reached, obs_verbs = seen[name]
        if obs_level != exp_level or obs_reached != exp_reached:
            raise ValueError(
                f"crate {name} mismatch: observed=({obs_level!r}, {obs_reached!r}) "
                f"expected=({exp_level!r}, {exp_reached!r})"
            )
        if obs_level != "runs from frob" and obs_verbs != "—":
            raise ValueError(f"unreachable crate {name} lists linked verbs: {obs_verbs!r}")
        if log_rows:
            print(
                f"crate={name} level={obs_level!r} reached_by={obs_reached!r} linked_verbs={obs_verbs!r}",
                flush=True,
            )

    return sorted(default_verbs), sorted(referee_verbs)


def check_prose(text):
    # The original editions and target layout have their own historical crate counts.
    text = re.sub(r"## Where v1.0 came from.*?## The design loop", "", text, flags=re.DOTALL)
    text = re.sub(r"Target \(§34.1.*?## Reading paths", "", text, flags=re.DOTALL)
    prose = " ".join(text.lower().split())
    for stale in (
        r"\b(?:\d+|eighteen|twenty|thirty-seven|thirty-nine|forty-three) (?:workspace )?crates\b",
        r"\b(?:\d+|thirty-seven|thirty-nine|forty-three) (?:program )?(?:bets|goals) below",
        r"\b\d+ (?:of \d+ )?(?:foundation )?gates (?:passed|in |are )",
        r"(?:have not been created in the (?:issue )?tracker|no (?:beads|issue tracker) (?:exist|yet))",
        r"(?:every|each|all) gates? (?:has|have) (?:a )?registered (?:negative )?control",
        r"rival as (?:the )?denominator",
    ):
        if match := re.search(stale, prose.replace("*", "")):
            raise ValueError(f"stale live claim: {match[0]}")
    for required in ("br ready --json", "r = sum(capped x) / sum(capped a)", "ten-fold is a target"):
        if required not in prose:
            raise ValueError(f"missing {required}")


HOME_META_HEDGED = re.compile(r"\b(?:roadmap|explore the plan|planned\s+[\w\s-]*search)\b", re.IGNORECASE)
HOME_META_TAGS = (
    ("title", r"<title>([^<]+)</title>"),
    ("description", r'<meta name="description" content="([^"]+)"'),
    ("og:title", r'<meta property="og:title" content="([^"]+)"'),
    ("og:description", r'<meta property="og:description" content="([^"]+)"'),
    ("og:image:alt", r'<meta property="og:image:alt" content="([^"]+)"'),
    ("twitter:title", r'<meta name="twitter:title" content="([^"]+)"'),
    ("twitter:description", r'<meta name="twitter:description" content="([^"]+)"'),
    ("twitter:image:alt", r'<meta name="twitter:image:alt" content="([^"]+)"'),
)


def check_home_metadata(html):
    head = html.split("<head>", 1)[1].split("</head>", 1)[0]
    for name, pattern in HOME_META_TAGS:
        match = re.search(pattern, head)
        if not match:
            raise ValueError(f"rendered home head missing {name}")
        if bad := HOME_META_HEDGED.search(match[1]):
            raise ValueError(f"rendered home {name} uses ruled-out plan copy: {bad[0]}")


def check_build_metadata(build_ts):
    share_block = build_ts.split("const home = {", 1)[1].split("};", 1)[0]
    root_block = build_ts.split('path: "/",', 1)[1].split("body: home(", 1)[0]
    for label, block in (("home share alt", share_block), ("home page metadata", root_block)):
        if bad := HOME_META_HEDGED.search(block):
            raise ValueError(f"build.ts {label} uses ruled-out plan copy: {bad[0]}")


def check_home(home, passed):
    pill = re.search(r'<p class="pill">.*?(\d+) gates? passed</p>', home)
    counts = re.findall(r"(\d+) gates? passed\b", home)
    if not pill or len(counts) < 2 or any(int(n) != passed for n in counts):
        raise ValueError(f"home pill and body expected {passed} gates passed, observed {counts}")
    if "<head>" in home:
        check_home_metadata(home)


TARGET = re.compile(r"\b(?:target\w*|goals?|budget\w*|aim\w*|plan\w*|proposed|illustrat\w*)\b", re.IGNORECASE)
CARD_LABEL = re.compile(r'\[\s*"(256|2 s)"\s*,\s*"([^"]*)"')


def check_preview(copy):
    if re.search(r"preview (?:is|shows|means|proves|confirms|runs) (?:live |trained |model |real )*inference", copy):
        raise ValueError("preview presented as inference")
    if "preview" in copy and not re.search(r"preview[^.]*\b(?:paused|loading|without|before|unavailable|off)\b", copy):
        raise ValueError("preview needs an explicit model limitation")


def check_model_guide(kitchen):
    panel = kitchen.partition('id="wm-panel"')[2].split("</section>", 1)[0]
    guide = panel.partition('id="model-guide">')[2].split("</p>", 1)[0]
    copy = " ".join(re.sub(r"<[^>]+>", " ", guide).lower().split())
    check_preview(copy)
    for word in ("preview", "webgpu", "prediction", "applied", "baseline"):
        if word not in copy:
            raise ValueError(f"kitchen model guide missing {word}")


def check_claims(home, body, question):
    """A roadmap or gate pill elsewhere cannot qualify a claim."""
    hero = home.split('<section class="hero"', 1)[1].split("</section>", 1)[0]
    cta = hero.partition('<div class="cta">')[2].split("</div>", 1)[0]
    if not re.match(r'\s*<a\b[^>]*href="/kitchen/"[^>]*>[^<]*kitchen', cta, re.IGNORECASE):
        raise ValueError("the first hero action must open the kitchen")
    copy = " ".join(re.sub(r"<[^>]+>", " ", hero).lower().split())
    check_preview(copy)
    for word in ("simulation", "width", "headroom", "clear floor"):
        if word not in copy:
            raise ValueError(f"hero missing {word}")
    if re.search(r"\b(?:badas|webgpu|applied)\b", copy):
        raise ValueError("model instructions belong with the kitchen controls")
    if re.search(r'data-n="fits">\s*0\s*<', hero):
        raise ValueError("uninitialized fit count")
    for sentence in re.split(r"[.!?]\s+", copy):
        if not TARGET.search(sentence) and re.search(
            r"\b(?:designs the bodies|(?:works out|generates|synthesizes) (?:the )?controllers|"
            r"(?:runs|tests|simulates)[^.!?]*thousands of worlds|"
            r"(?:hands back|delivers|exports|returns|gives you)[^.!?]*build packets?)\b",
            sentence,
        ):
            raise ValueError("unsupported delivery claim in hero")
    # Qualify the number in its own label, even when a reader skips the longer note.
    labels = dict(CARD_LABEL.findall(home))
    for number in ("256", "2 s"):
        if not TARGET.search(labels.get(number, "")):
            raise ValueError(f"missing target label on {number} card")
    for chapter in ("preflight", "batch"):
        panel = body.partition(f'id: "{chapter}"')[2].split("body: figure(", 1)[0]
        if not TARGET.search(panel):
            raise ValueError(f"unscoped {chapter} figure")
    for line in question.splitlines():
        if re.search(r"\b(?:256|two seconds|thousands of worlds)\b", line, re.IGNORECASE) and not TARGET.search(line):
            raise ValueError(f"unscoped example {line.strip()}")


def check_world_model(prose, gates):
    row = next(line for line in prose.splitlines() if line.startswith("| World-Model Airlock ("))
    names = {g["id"] for g in gates if g["id"].startswith("GATE-WM-")}
    if not names or set(re.findall(r"GATE-WM-[\w.-]+", row)) != names:
        raise ValueError("WP-83 gate identifiers disagree with registry")


class FirstRun(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.readme = (ROOT / "README.md").read_text()
        cls.build = (ROOT / "web/src/build.ts").read_text()
        cls.home = (ROOT / "web/src/home.ts").read_text()
        cls.kitchen = (ROOT / "web/src/kitchen/page.ts").read_text()
        cls.body = (ROOT / "web/src/chapters/body.ts").read_text()
        cls.question = (ROOT / "web/src/chapters/question.ts").read_text()
        cls.gates = registry("registries/gates.toml")["gate"]
        cls.status = region(cls.readme, "status")
        cls.crates = region(cls.readme, "crates")
        cls.prose = cls.readme
        for name in ("crates", "status", "bets", "goals"):
            cls.prose = cls.prose.replace(region(cls.readme, name), "")

    def test_workspace_and_tracker(self):
        workspace = registry("Cargo.toml")["workspace"]
        members = {
            registry(d / "Cargo.toml")["package"]["name"]
            for pattern in workspace["members"]
            for d in ROOT.glob(pattern)
            if (d / "Cargo.toml").is_file() and str(d.relative_to(ROOT)) not in workspace["exclude"]
        }
        default_verbs, referee_verbs = check_crate_table(self.readme, ROOT, log_rows=True)
        self.assertEqual(members, set(workspace_metadata(ROOT)))
        self.assertNotIn("lossless", self.readme.lower())
        self.assertIn("URDF and MJCF import with a loss report", self.readme)
        self.assertIn("RC2-01", self.readme)
        self.assertIn("RC2-02", self.readme)
        self.assertTrue((ROOT / ".beads/issues.jsonl").stat().st_size)
        features = registry("crates/frob-cli/Cargo.toml")["features"]
        self.assertNotIn("referee", features["default"])
        self.assertIn("frob-verbs/referee", features["referee"])
        self.assertIn("Historical snapshot", (ROOT / "CHANGELOG.md").read_text().split("Scope window")[0])
        check_prose(self.prose)
        self.assertIn(f"\n{DISCOVER}\n{G1}\n", self.prose)
        for item in (
            "FROB-REF-790",
            "FROB-REF-724",
            "foundation/referee/compiled",
            "--features referee",
            "960 free steps",
            "scripts/e2e/sim_run_referee_g1.sh",
        ):
            self.assertIn(item, self.prose)
        print(
            f"workspace={len(members)} tracker=.beads/issues.jsonl "
            f"linked_verbs_default={len(default_verbs)} linked_verbs_referee={len(referee_verbs)} "
            f"CLI features={features}"
        )

    def test_crate_table_negative_control(self):
        mutated = self.readme.replace(
            "| `frob-io` | library with tests, not reachable yet | — | — |",
            "| `frob-io` | runs from frob | `frob` | — |",
            1,
        )
        self.assertNotEqual(mutated, self.readme)
        with self.assertRaises(ValueError) as ctx:
            check_crate_table(mutated, ROOT, log_rows=False)
        self.assertIn("frob-io", str(ctx.exception))

    def test_bets_and_goals(self):
        for key, path in (("bet", "crates/frob-conformance/registry/bets.toml"), ("goal", "registries/goals.toml")):
            expected = [row["id"] for row in registry(path)[key]]
            seen = re.findall(r"^\| `([^`]+)` \|", region(self.readme, key + "s"), re.MULTILINE)
            self.assertCountEqual(expected, seen)
            print(f"{key}s expected={len(expected)} observed={len(seen)}")

    def test_gate_rows_and_home(self):
        rows = [
            [v.strip() for v in line.split("|")[1:-1]] for line in self.status.splitlines() if line.startswith("|")
        ][2:]
        self.assertCountEqual([g["id"] for g in self.gates], [r[0].removesuffix(" ✖") for r in rows])
        table = {r[0].removesuffix(" ✖"): r for r in rows}
        passed = missing = kills = 0
        for gate in self.gates:
            row = table[gate["id"]]
            cells = gate_cells(gate)
            if cells is None:
                self.assertTrue(row[0].endswith(" ✖"), gate["id"])
                kills += 1
                continue
            status, control = cells
            self.assertEqual(status, row[3].split(":")[0], gate["id"])
            self.assertEqual(control, row[5], gate["id"])
            passed += status == "pass"
            missing += not gate["controls"]
        self.assertIn(f"Summary: {len(rows)} gates (", self.status)
        self.assertIn(f", pass: {passed},", self.status)
        self.assertIn(f"no registered control: {missing})", self.status)
        self.assertIn("gateProgress(o.gates)", self.home)
        self.assertRegex(self.home, r'<p class="pill">.*?\$\{progress\}</p>')
        self.assertRegex(self.home, r'<section class="libcta".*?\$\{progress\}')
        self.assertNotRegex(self.home, r"\b\d+ gates? passed\b")
        check_claims(self.home, self.body, self.question)
        check_build_metadata(self.build)
        check_model_guide(self.kitchen)
        check_world_model(self.prose, self.gates)
        if site := os.getenv("FROB_STUDIO_SITE"):
            check_home((Path(site) / "index.html").read_text(), passed)
            check_model_guide((Path(site) / "kitchen/index.html").read_text())
            print(f"rendered home={site} gates passed={passed}")
        print(
            f"rows={len(rows)} kills={kills} controlled={len(rows) - kills - missing}/{len(rows) - kills} "
            f"unregistered={missing} passed={passed} web=registry"
        )

    def test_home_claim_controls(self):
        def insert(sentence):
            return self.home.replace('<p class="lede">', '<p class="lede">' + sentence + " ", 1)

        def relabel(number, label):
            card = next(m for m in CARD_LABEL.finditer(self.home) if m[1] == number)
            return self.home[: card.start(2)] + label + self.home[card.end(2) :]

        check_claims(insert("The planned studio would generate controllers."), self.body, self.question)
        check_claims(relabel("256", "per-GPU goal"), self.body, self.question)
        check_claims(relabel("2 s", "preflight budget"), self.body, self.question)
        for name, plant in (
            ("workflow", insert("It designs the bodies and generates controllers.")),
            ("delivery", insert("The studio delivers a build packet.")),
            ("inference", insert("The camera preview proves live inference.")),
            ("instructions", insert("Look for a WebGPU prediction.")),
            ("secondary link", self.home.replace('<div class="cta">', '<div class="cta"><a href="#lab">Lab</a>', 1)),
            ("batch", relabel("256", "robots per batch")),
            ("latency", relabel("2 s", "design check")),
            ("link", self.home.replace('href="/kitchen/"', 'href="#lab"')),
            ("count", self.home.replace('data-n="fits">—', 'data-n="fits">0')),
        ):
            with self.subTest(name=name):
                self.assertNotEqual(plant, self.home)
                with self.assertRaises(ValueError):
                    check_claims(plant, self.body, self.question)
        with self.assertRaises(ValueError):
            check_claims(self.home, self.body, self.question + '\n"256 bodies on one GPU."')
        with self.assertRaises(ValueError):
            check_world_model(self.prose.replace("GATE-WM-03", "GATE-WM-99"), self.gates)

    def test_home_metadata_controls(self):
        check_build_metadata(self.build)
        for name, old, planted in (
            (
                "title",
                "FrankenRobotics · Every robot that can do the job",
                "FrankenRobotics · Kitchen simulation and robotics lab roadmap",
            ),
            (
                "description",
                (
                    "A robotics lab for AI agents. Describe a mission and get every robot that can do it, "
                    "why the others fail, and a build packet for the one you pick."
                ),
                (
                    "Run the kitchen simulation in your browser and explore the plan for finding every robot "
                    "that can do a job."
                ),
            ),
            (
                "og_image_alt",
                (
                    "A dark hall of robots facing a lit doorway. Those that fit it glow; the rest are dark. "
                    "Headline: Name the job. Get every robot that can do it."
                ),
                "A lineup of robots illustrates the planned mission search. The doorway highlights size alone.",
            ),
        ):
            with self.subTest(source=name):
                mutated = self.build.replace(old, planted, 1)
                self.assertNotEqual(mutated, self.build)
                with self.assertRaises(ValueError):
                    check_build_metadata(mutated)
        sample_head = (
            "<head>"
            "<title>FrankenRobotics · Every robot that can do the job</title>"
            '<meta name="description" content="A robotics lab for AI agents.">'
            '<meta property="og:title" content="FrankenRobotics · Every robot that can do the job">'
            '<meta property="og:description" content="A robotics lab for AI agents.">'
            '<meta property="og:image:alt" content="A dark hall of robots facing a lit doorway.">'
            '<meta name="twitter:title" content="FrankenRobotics · Every robot that can do the job">'
            '<meta name="twitter:description" content="A robotics lab for AI agents.">'
            '<meta name="twitter:image:alt" content="A dark hall of robots facing a lit doorway.">'
            "</head>"
        )
        check_home_metadata(sample_head)
        for name, old, planted in (
            ("title", "Every robot that can do the job", "Kitchen simulation and robotics lab roadmap"),
            ("description", "A robotics lab for AI agents.", "explore the plan for finding every robot"),
            ("alt", "A dark hall of robots facing a lit doorway.", "illustrates the planned mission search"),
        ):
            with self.subTest(rendered=name):
                mutated = sample_head.replace(old, planted, 1)
                self.assertNotEqual(mutated, sample_head)
                with self.assertRaises(ValueError):
                    check_home_metadata(mutated)

    def test_preview_is_distinct_from_applied_control(self):
        for plant in (
            self.kitchen.replace('id="model-guide"', 'id="elsewhere"'),
            self.kitchen.replace('id="model-guide">', 'id="model-guide">The preview proves live inference. '),
            self.kitchen.replace("Applied", "Received"),
            self.kitchen.replace("paused", "running"),
        ):
            self.assertNotEqual(plant, self.kitchen)
            with self.assertRaises(ValueError):
                check_model_guide(plant)

    def test_future_status(self):
        future = {
            "id": "future",
            "kind": "admission",
            "controls": ["a", "b"],
            "part": [{"milestone": "M2", "status": "pass"}, {"milestone": "M1", "status": "not-run"}],
        }
        self.assertEqual(gate_cells(future), ("pass", "2 of 2 caught"))
        future["part"].append({"milestone": "M2", "status": "fail", "controls_caught": 1})
        self.assertEqual(gate_cells(future), ("fail", "1 of 2 caught"))
        future["part"][-1]["status"] = "pass"
        with self.assertRaises(ValueError):
            gate_cells(future)
        home = '<p class="pill">Building M0 · 1 gate passed</p><p>1 gate passed</p>'
        check_home(home, 1)
        with self.assertRaises(ValueError):
            check_home(home.replace("1 gate", "0 gates", 1), 1)

    def test_prose_controls(self):
        for plant in (
            "eighteen crates",
            "18 workspace crates",
            "The thirty-seven program bets below",
            "Beads have not been created in the issue tracker",
            "Every gate has a registered negative control",
            "the strongest composed rival as denominator",
            "0 of 577 gates passed",
        ):
            with self.subTest(plant=plant), self.assertRaises(ValueError):
                check_prose(self.prose + "\n" + plant)
        with self.assertRaises(ValueError):
            check_prose(self.prose.replace("sum(capped X) / sum(capped A)", "sum(capped A) / sum(capped X)"))

    def test_deadline_examples(self):
        def show(times):
            return ", ".join("timeout" if t is None else str(t) for t in times)

        self.assertIn("Illustrative seconds, H = 100", self.prose)
        for label, a, b, c, expected in (
            ("Faster", [20], [40], [60], (40, 20)),
            ("Equal time", [10], [10], [30], (10, 10)),
            ("Censored", [10, 90], [50, None], [90, 80], (150, 100)),
        ):
            self.assertEqual(pooled(a, b, c, 100), expected)
            x, y = expected
            self.assertIn(f"| {label} | {show(a)} | {show(b)} | {show(c)} | {x} / {y} = {x / y:g} |", self.prose)
        ratio = Fraction(*pooled([10, 90], [50, None], [90, 80], 100))
        self.assertEqual(ratio, Fraction(3, 2))
        self.assertNotIn(ratio, [Fraction(100, 150), Fraction(50, 10), (Fraction(50, 10) + Fraction(100, 90)) / 2])
        self.assertEqual(pooled([10, 90], [50, 120], [100, 30], 100), (130, 100))
        with self.assertRaises(ValueError):
            pooled([10, 90], [50], [90, 80], 100)

    def test_oracle_source(self):
        oracle = registry("tests/fixtures/oracle/fsim/g1_fd_digest.toml")
        stack = registry("franken-stack.lock")["foundation"]
        self.assertEqual(oracle["pin"], next(p["git_rev"] for p in stack if p["id"] == "FD-FSIM"))
        self.assertEqual(oracle["status"], "active")
        self.assertEqual(oracle["payload"]["rollout_steps"], 960)
        for field in ("fd_digest", "rollout_2s_digest"):
            self.assertRegex(oracle["payload"][field], "^[0-9a-f]{64}$")

    def test_checkout_revision_without_git_uses_rch_build_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            old = os.environ.get("RCH_BUILD_SOURCE")
            os.environ["RCH_BUILD_SOURCE"] = "deadbeef-overlay-test"
            try:
                self.assertEqual(checkout_revision(Path(tmp)), "deadbeef-overlay-test")
                os.environ.pop("RCH_BUILD_SOURCE", None)
                self.assertEqual(checkout_revision(Path(tmp)), "no-git-checkout")
            finally:
                if old is None:
                    os.environ.pop("RCH_BUILD_SOURCE", None)
                else:
                    os.environ["RCH_BUILD_SOURCE"] = old


def checkout_revision(root=ROOT):
    """Return git HEAD when `.git` is present, else RCH_BUILD_SOURCE for clean-overlay checkouts."""
    if (root / ".git").exists():
        try:
            return subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=root, text=True, timeout=10, stderr=subprocess.DEVNULL
            ).strip()
        except (OSError, subprocess.SubprocessError):
            pass
    return os.getenv("RCH_BUILD_SOURCE", "").strip() or "no-git-checkout"


def examples(binary, features, expected_linked_verbs=None):
    """Exercise a specified central build in an empty ledger. No local or PATH fallback."""
    binary = Path(binary).absolute()
    scratch = os.getenv("BIG_SCRATCH") or tempfile.gettempdir()
    store = Path(tempfile.mkdtemp(prefix="studio-g1-", dir=scratch)) / "store.db"
    verify = unittest.TestCase()
    with binary.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    print(f"binary={binary} sha256={digest} expected_features={features}")

    def run(command, expected):
        argv = command.split()
        print(f"command={command} expected_exit={expected}", flush=True)
        proc = subprocess.run(
            [binary, *argv[1:]], env={"FROB_STORE": str(store)}, stdout=subprocess.PIPE, timeout=45, check=False
        )
        print(f"observed_exit={proc.returncode}", flush=True)
        try:
            doc = json.loads(proc.stdout)
        except (ValueError, UnicodeDecodeError) as error:
            raise ValueError(f"{command} did not return one JSON envelope: {error}") from error
        print(json.dumps(doc, sort_keys=True), flush=True)
        if proc.returncode == 2:
            verify.assertEqual(doc["exit"], 2)
            verify.assertTrue(doc["result"]["findings"])
            verify.fail(f"{command} completed with findings, so oracle agreement is unverified")
        verify.assertEqual(proc.returncode, expected)
        verify.assertEqual(doc["exit"], expected)
        verify.assertEqual(doc["schema"], "frob.envelope/1")
        verify.assertEqual(doc["verb"], "capabilities" if command == DISCOVER else "sim.run")
        verify.assertIs(doc["ok"], expected == 0)
        return doc

    rows = run(DISCOVER, 0)["result"]["capabilities"]
    verbs = [row for row in rows if "verb" in row]
    verify.assertCountEqual([v["name"] for v in registry("registries/verbs.toml")["verb"]], [v["verb"] for v in verbs])
    frame, = (row for row in rows if "verb" not in row)
    verify.assertEqual((frame["id"], frame["crate"], frame["kind"]), ("cap:frame-typing", "frob-lie", "kernel"))
    verify.assertEqual(frame["gates"], ["GATE-MARROW-01"])
    verify.assertEqual(frame["verbs"], [])
    verify.assertEqual(frame["linked"], features == "referee")
    for row in rows:
        verify.assertIsInstance(row["linked"], bool)
        verify.assertEqual(row["status"], "partial" if row["linked"] else "not-in-build")
    verify.assertTrue(next(v["linked"] for v in verbs if v["verb"] == "sim.run"))
    if expected_linked_verbs is not None:
        observed_linked = sorted(v["verb"] for v in verbs if v["linked"])
        verify.assertEqual(observed_linked, sorted(expected_linked_verbs))
        print(f"verified linked_verbs={len(observed_linked)} features={features} matches README crates table", flush=True)
    if features == "default":
        refusal = run(G1, 5)["refusal"]
        verify.assertEqual((refusal["code"], refusal["pointer"]), ("FROB-REF-790", "foundation/referee/compiled"))
        verify.assertFalse(store.exists())
        print("observed referee=disabled (FROB-REF-790)")
    else:
        oracle = registry("tests/fixtures/oracle/fsim/g1_fd_digest.toml")
        pinned = oracle["payload"]
        runs = []
        for key in ("first-g1", "repeat-g1"):
            doc = run(G1.replace("first-g1", key), 0)
            evidence = doc["evidence"]
            verify.assertEqual(
                [evidence[k] for k in ("class", "tier", "reality", "seed")], ["Estimated", "referee", "no-claim", "0"]
            )
            result = doc["result"]
            verify.assertEqual((result["steps"], result["outcome"], result["findings"]), (960, "completed", []))
            verify.assertEqual((result["oracle_match"], result["rollout_match"]), ("equal", "equal"))
            verify.assertEqual(result["oracle_pin"], oracle["pin"])
            verify.assertEqual(result["oracle_fd_digest"], pinned["fd_digest"])
            verify.assertEqual(result["t0"]["forward_dynamics_digest"], pinned["fd_digest"])
            verify.assertEqual(result["oracle_rollout_digest"], pinned["rollout_2s_digest"])
            verify.assertEqual(result["final_state_digest"], pinned["rollout_2s_digest"])
            for flag in ("execution_authorized", "hardware_safety_signoff", "sim_to_real_certified"):
                verify.assertIs(result[flag], False)
            for field in ("run", "chunks", "trace"):
                verify.assertTrue(result[field])
            runs.append(result)
        verify.assertIs(runs[1]["reproduced"], True)
        verify.assertNotEqual(runs[0]["trace"], runs[1]["trace"])
        for field in ("run", "chunks"):
            verify.assertEqual(runs[0][field], runs[1][field])
        print("observed referee=enabled evidence=Estimated reality=no-claim traces=2 oracle matches=2/2 per trace")
    batch = G1.replace("referee", "batch-cpu").replace("first-g1", "batch-g1").replace("--seconds 2", "--seconds 0.02")
    if features == "default":
        refusal = run(batch, 5)["refusal"]
        verify.assertEqual((refusal["code"], refusal["pointer"]), ("FROB-REF-790", "foundation/referee/compiled"))
        verify.assertFalse(store.exists())
    else:
        doc = run(batch, 0)
        verify.assertEqual(doc["evidence"]["tier"], "batch-cpu")
        answer = doc["result"]["batch"]
        verify.assertEqual((answer["population"], answer["completed"], len(answer["rows"])), (1, 1, 1))
        verify.assertEqual(answer["rows"][0]["status"], "completed")
    refusal = run(G1.replace("referee", "gpu-cuda").replace("first-g1", "gpu-g1"), 5)["refusal"]
    verify.assertEqual((refusal["code"], refusal["pointer"]), ("FROB-REF-724", "/tier"))


if __name__ == "__main__":
    revision = checkout_revision(ROOT)
    readme_digest = hashlib.sha256((ROOT / "README.md").read_bytes()).hexdigest()
    print(f"checkout={revision} README.sha256={readme_digest}", flush=True)
    if sys.argv[1:] == ["--first-run"]:
        default_verbs, referee_verbs = check_crate_table((ROOT / "README.md").read_text(), ROOT, log_rows=True)
        missing = False
        for build, var, expected_verbs in (
            ("default", "FROB_DEFAULT_BIN", default_verbs),
            ("referee", "FROB_REFEREE_BIN", referee_verbs),
        ):
            path = os.getenv(var)
            if not path or not Path(path).is_file() or not os.access(path, os.X_OK):
                print(f"UNTESTED features={build} missing executable {var} commands={DISCOVER!r}, {G1!r}")
                missing = True
            else:
                examples(path, build, expected_linked_verbs=expected_verbs)
        sys.exit(77 if missing else 0)
    unittest.main(verbosity=2)
