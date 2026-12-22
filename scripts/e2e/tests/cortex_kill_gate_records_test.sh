#!/usr/bin/env bash
# Exercise the production Cortex decision reader with live seeds and isolated
# synthetic ADRs. The full end-to-end script also runs the Rust register validator.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$here/../.." || exit 1
# shellcheck source=scripts/lib/envelope.sh
source scripts/lib/envelope.sh

rc=0
bash "$here/cortex_kill_gate_records.sh" --dry-run || rc=$?
[ "$rc" = 77 ]
scratch="$(frob_scratch_dir "cortex-decisions-$$-$RANDOM")"
frob_disk_preflight "$scratch" 1
mkdir -p "$scratch"
python3 -I -B - "$scratch" <<'PY'
import copy
import sys
import tomllib
import unittest
from pathlib import Path

sys.path.insert(0, str(Path("scripts/e2e").resolve()))
import cortex_kill_gate_records as check

scratch = Path(sys.argv[1])
rows = tomllib.loads(Path("registries/gates.toml").read_text(encoding="utf-8"))["gate"]
raw_seeds = Path("crates/frob-conformance/tests/fixtures/kill_ledger/cortex.ids").read_text(encoding="utf-8")
seeds = check.read_seeds(raw_seeds)


def adr_text(gate, outcome="fired", session="synthetic-review", excluded="synthetic-author"):
    # The fields checked by this reader, in docs/adr/TEMPLATE-KILL-DECISION.md form.
    text = (f"- **Recording session:** `{session}`\n"
            f"- **Implementer sessions excluded:** `{excluded}`\n"
            f"- **Trigger as registered:** `{gate['trigger']}`\n"
            f"- **Outcome:** `{outcome}`\n")
    if outcome == "fired":
        text += f"- **Fallback in force (if `fired`):** `{gate['fallback']}`\n"
    return text


class DecisionTests(unittest.TestCase):
    def setUp(self):
        self.root = scratch / self._testMethodName
        self.rows = copy.deepcopy(rows)
        self.index = {g["id"]: g for g in self.rows}
        # Isolate the two records this synthetic decision reads. Do not depend
        # on the live decisions being empty at a later milestone.
        self.key = "KILL-LEARNKERN"
        self.gate = self.index[self.key]
        self.rows = [self.gate] + [self.index[k] for k in self.gate["reads"]]
        self.seeds = {self.key: seeds[self.key]}
        self.adr = self.root / "docs/adr/ADR-KILL-LEARNKERN-M2.md"
        self.adr.parent.mkdir(parents=True)
        self.entry = dict(outcome="fired", adr=self.adr.relative_to(self.root).as_posix(),
                          date="2026-12-21", session="synthetic-review", receipts=[])
        self.gate["decision"] = self.entry
        self.adr.write_text(adr_text(self.gate), encoding="utf-8")

    def inspect(self):
        return check.inspect(self.root, self.rows, self.seeds)[self.key]

    def test_current_register(self):
        self.assertEqual(set(check.inspect(Path("."), rows, seeds)), check.KILLS)
        self.assertEqual(len(seeds), 9)

    def test_inspected_parts_are_observed(self):
        gates = [copy.deepcopy(g) for g in rows if g["id"].startswith("GATE-CORTEX-")]
        rank = next(g for g in gates if g["id"] == "GATE-CORTEX-12")
        rank["part"][1]["status"] = "blocked"
        self.assertEqual(check.cortex_parts(gates)[rank["id"]], ["M3=not-run", "M4=blocked"])
        with self.assertRaisesRegex(ValueError, "duplicate-id"):
            check.cortex_parts(gates + [rank])
        with self.assertRaisesRegex(ValueError, "GATE-CORTEX-12: unexpected or missing"):
            check.cortex_parts([g for g in gates if g is not rank])
        rank["part"] = []
        with self.assertRaisesRegex(ValueError, "GATE-CORTEX-12: no milestone parts"):
            check.cortex_parts(gates)

    def test_killed_plant_changes_only_the_selected_part(self):
        raw = Path("registries/gates.toml").read_text(encoding="utf-8")
        original = tomllib.loads(raw)
        for before in ("not-run", "fail", "killed"):
            with self.subTest(before=before):
                changed = copy.deepcopy(original)
                target = next(g for g in changed["gate"] if g["id"] == "GATE-CORTEX-02")
                self.assertEqual([p["milestone"] for p in target["part"]], ["M2"])
                target["part"] = [dict(milestone="M2", status="killed", measured="", evidence=[],
                                       recorded=dict(date="", session="", implemented_by=""))]
                start = raw.index('[[gate.part]]', raw.index('id = "GATE-CORTEX-02"'))
                end = raw.index("\n[[gate]]\n", start)
                simulated = raw[:start] + (
                    f'[[gate.part]]\nmilestone = "M2"\nstatus = "{before}"\n'
                    'detail = "old decision"\nfallback = "previous policy"\n'
                ) + raw[end:]
                self.assertEqual(tomllib.loads(check.plant_missing_fallback(simulated)), changed)

    def test_absent_duplicate_and_drift(self):
        with self.assertRaisesRegex(ValueError, "missing seed"):
            check.read_seeds(raw_seeds.replace(f"{self.key} {self.seeds[self.key]}", ""))
        with self.assertRaisesRegex(ValueError, "repeated seed"):
            check.read_seeds(raw_seeds + f"\n{self.key} {self.seeds[self.key]}\n")
        with self.assertRaisesRegex(ValueError, "duplicate-id"):
            check.inspect(self.root, self.rows + [self.gate], self.seeds)
        for field in ("trigger", "fallback"):
            before = self.gate[field]
            self.gate[field] += " changed"
            with self.assertRaisesRegex(ValueError, "trigger or fallback changed"):
                self.inspect()
            self.gate[field] = before

    def test_fired_requires_both_quotes(self):
        self.assertEqual(self.inspect(), ["fired"])
        for missing in ("trigger", "fallback"):
            # A quotation elsewhere in the file cannot repair an edited decision.
            changed = dict(self.gate)
            changed[missing] += " edited"
            self.adr.write_text(adr_text(changed) + self.gate[missing], encoding="utf-8")
            with self.assertRaisesRegex(ValueError, f"{missing} missing"):
                self.inspect()

    def test_outcome_and_session_must_match_the_decision(self):
        for text, problem in (
            (adr_text(self.gate, "not-fired") + self.gate["fallback"], "outcome"),
            (adr_text(self.gate) + "- **Outcome:** `not-fired`\n", "outcome"),
            (adr_text(self.gate, session="other"), "recording session"),
            (adr_text(self.gate, excluded="other, synthetic-review"), "recording session"),
        ):
            with self.subTest(problem=problem):
                self.adr.write_text(text, encoding="utf-8")
                with self.assertRaisesRegex(ValueError, problem):
                    self.inspect()

    def test_altalgo_reads_only_its_own_scope(self):
        key = "KILL-ALTALGO"
        gate = self.index[key]
        path = "docs/adr/ADR-KILL-ALTALGO-M4.md"
        gate["decision"] = [dict(self.entry, adr=path, scope="algorithm:sac"),
                            dict(self.entry, adr=path, scope="algorithm:td3", outcome="not-reached")]
        base = "## Scope: algorithm:sac\n" + adr_text(gate)
        other = "## Scope: algorithm:td3\n" + adr_text(gate, "not-reached")
        def read(body):
            (self.root / path).write_text(body, encoding="utf-8")
            return check.inspect(self.root, [gate], {key: seeds[key]})[key]
        self.assertEqual(read(other + base), ["fired", "not-reached"])
        for text in (other, other + base + base, other + base.replace("sac", "sac-extra")):
            with self.assertRaisesRegex(ValueError, "scope"):
                read(text)
        with self.assertRaisesRegex(ValueError, "outcome"):
            read(other.replace("not-reached", "fired") + base)

    def test_missing_or_unmatched_adr(self):
        self.entry["adr"] = "elsewhere.md"
        with self.assertRaisesRegex(ValueError, "non-canonical ADR"):
            self.inspect()
        self.gate["decision"] = []
        with self.assertRaisesRegex(ValueError, "ADR without a decision"):
            self.inspect()

    def test_optional_receipt_list_depends_on_outcome(self):
        self.entry.pop("receipts")
        for outcome in ("fired", "not-reached", "deferred"):
            with self.subTest(outcome=outcome):
                self.entry["outcome"] = outcome
                self.adr.write_text(adr_text(self.gate, outcome), encoding="utf-8")
                if outcome == "deferred":
                    self.entry.update(deferred_to="M3", reason="synthetic")
                self.assertEqual(self.inspect(), [outcome])
        self.entry.pop("deferred_to")
        self.entry.pop("reason")
        self.entry["outcome"] = "not-fired"
        self.adr.write_text(adr_text(self.gate, "not-fired"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "no supporting receipt"):
            self.inspect()
        self.entry["receipts"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "invalid receipt list"):
            self.inspect()
        self.entry["receipts"] = [0]
        with self.assertRaisesRegex(ValueError, "invalid receipt hash"):
            self.inspect()

    def test_fallback_form_must_belong_to_a_fired_decision(self):
        self.entry["fallback_form"] = "unregistered fallback"
        with self.assertRaisesRegex(ValueError, "unknown fallback"):
            self.inspect()
        self.entry["fallback_form"] = self.gate["fallback"]
        self.assertEqual(self.inspect(), ["fired"])
        self.entry["outcome"] = "not-reached"
        self.adr.write_text(adr_text(self.gate, "not-reached"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "fallback without a fired decision"):
            self.inspect()

    def test_receipt_citation_and_contents(self):
        self.entry["outcome"] = "not-fired"
        self.adr.write_text(adr_text(self.gate, "not-fired"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "no supporting receipt"):
            self.inspect()
        for kind in ("gates", "pilots"):
            body = f'{{"kind":"synthetic","source":"{kind}"}}'.encode()
            digest = check.hash_hex(body)
            path = self.root / "receipts" / kind / f"{digest}.json"
            path.parent.mkdir(parents=True)
            self.entry["receipts"] = [f"b3:{digest}"]
            with self.assertRaisesRegex(ValueError, "unresolved receipt"):
                self.inspect()
            path.write_bytes(body)
            with self.assertRaisesRegex(ValueError, "does not cite"):
                self.inspect()
            self.adr.write_text(adr_text(self.gate, "not-fired") + digest, encoding="utf-8")
            self.assertEqual(self.inspect(), ["not-fired"])
            path.write_bytes(body + b" ")
            with self.assertRaisesRegex(ValueError, "unresolved receipt"):
                self.inspect()

    def test_fired_cites_any_measurement_it_uses(self):
        body = b'{"kind":"synthetic"}'
        digest = check.hash_hex(body)
        path = self.root / "receipts" / "gates" / f"{digest}.json"
        path.parent.mkdir(parents=True)
        path.write_bytes(body)
        self.entry["receipts"] = [digest]
        for suffix in ("", digest + "a"):
            self.adr.write_text(adr_text(self.gate) + suffix, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "does not cite"):
                self.inspect()
        self.adr.write_text(adr_text(self.gate) + "b3:" + digest, encoding="utf-8")
        self.assertEqual(self.inspect(), ["fired"])

    def test_self_certification_in_either_input(self):
        for name in self.gate["reads"]:
            part = self.index[name]["part"][0]
            part["recorded"] = {"implemented_by": "synthetic-other, synthetic-review"}
            with self.assertRaisesRegex(ValueError, "recording session"):
                self.inspect()
            part["recorded"] = {}

    def test_session_prefix_alone_is_not_an_identity(self):
        self.entry["session"] = "session:"
        self.adr.write_text(adr_text(self.gate, session="session:"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "recording session"):
            self.inspect()

    def test_recorder_alias_cannot_hide_in_read_gate(self):
        part = self.index["GATE-CORTEX-02"]["part"][0]
        for session, implementer in (("review", "session:review"), ("session:review", "review")):
            with self.subTest(session=session):
                self.entry["session"] = session
                self.adr.write_text(adr_text(self.gate, session=session), encoding="utf-8")
                part["recorded"] = {"implemented_by": f"other, {implementer}-2"}
                self.assertEqual(self.inspect(), ["fired"])
                part["recorded"] = {"implemented_by": f"other, {implementer}"}
                with self.assertRaisesRegex(ValueError, "recording session"):
                    self.inspect()

    def test_recorder_alias_cannot_hide_in_adr(self):
        for session, implementer in (("review", "session:review"), ("session:review", "review")):
            with self.subTest(session=session):
                self.entry["session"] = session
                self.adr.write_text(adr_text(self.gate, session=session, excluded=f"other, {implementer}"),
                                    encoding="utf-8")
                with self.assertRaisesRegex(ValueError, "ADR recording session"):
                    self.inspect()

    def test_every_reading_checked(self):
        self.adr.write_text(adr_text(self.gate, "deferred"), encoding="utf-8")
        self.gate["decision"] = [
            dict(self.entry, outcome="deferred", deferred_to="M3", reason="synthetic"),
            dict(self.entry, outcome="not-reached", exit="M3", adr="docs/adr/ADR-KILL-LEARNKERN-M3.md"),
        ]
        with self.assertRaisesRegex(ValueError, "missing docs/adr"):
            self.inspect()
        later = self.root / self.gate["decision"][1]["adr"]
        later.write_text(adr_text(self.gate, "not-reached"), encoding="utf-8")
        self.assertEqual(self.inspect(), ["deferred", "not-reached"])
        self.gate["decision"][0]["outcome"] = "typo"
        with self.assertRaisesRegex(ValueError, "unknown outcome"):
            self.inspect()


unittest.main(argv=[sys.argv[0]], verbosity=2)
PY

# Exercise just the reporting step with a prebuilt emitter. No Rust test or
# product measurement runs in this self-test.
tool="${FROB_E2E_TOOL:-$PWD/target/debug/frob-e2e}"
if [ ! -x "$tool" ]; then
  printf 'SKIP Cortex transcript validation (prebuilt frob-e2e unavailable)\n'
  exit 0
fi
(
  export FROB_E2E_TOOL="$tool" E2E_SMALL=1 E2E_LOGS_ROOT="$scratch/logs" E2E_SCRATCH_ROOT="$scratch/work"
  # shellcheck source=scripts/e2e/cortex_kill_gate_records.sh
  source "$here/cortex_kill_gate_records.sh"
  e2e_init cortex_records_test N23b-16
  e2e_step inspect "Read the current register without recording results"
  e2e_cmd --name inspect_records -- python3 -I -B "$here/cortex_kill_gate_records.py" \
    "$E2E_REPO_ROOT" "$E2E_REPO_ROOT/registries/gates.toml" \
    "$E2E_REPO_ROOT/crates/frob-conformance/tests/fixtures/kill_ledger/cortex.ids"
  _cortex_log_records "$E2E_LAST_STDOUT"
)
logdir="$scratch/logs/cortex_records_test"
log="$logdir/$(cat "$logdir/LATEST").ndjson"
"$tool" lint "$log"
python3 -I -B - "$log" <<'PY'
import json, sys
from pathlib import Path

events = [json.loads(line) for line in Path(sys.argv[1]).read_text().splitlines()]
starts = [e for e in events if e["event"] == "start"]
seen = [e["step"].removeprefix("record_") for e in starts if e["step"].startswith("record_")]
summary = [e["title"] for e in starts if e["step"] == "registry_summary"]
assert len(seen) == len(set(seen)) == 31
assert summary == ["Records inspected: " + " ".join(seen)]
assert not events[-1]["gates_claimable"] and not events[-1]["gates"]
PY
