"""Read the N33c-27 observations from one complete libtest --show-output run."""

import re
import sys
from pathlib import Path


def observations(stdout: str) -> tuple[int, int, int, int, int, int, int, str]:
    lines = stdout.splitlines()
    passed = re.findall(r"^test (\w+) \.\.\. ok$", stdout, re.MULTILINE)
    summaries = [line for line in lines if line.startswith("test result:")]
    result = (
        f"test result: ok. {len(passed)} passed; 0 failed; 0 ignored; "
        "0 measured; 0 filtered out;"
    )
    if (
        len(summaries) != 1
        or not summaries[0].startswith(result)
        or len(set(passed)) != len(passed)
    ):
        raise ValueError("expected one unfiltered, successful ids_oracle run")

    # Match the producing test as well as the observation. In particular, a
    # zero-test libtest process also exits successfully.
    producers = {
        "roundtrips": "franken_kernel_text_forms_agree",
        "malformed": "malformed_rejected_by_both",
        "noncanonical": "noncanonical_hex_is_rejected_locally_and_audited_upstream",
    }
    records = {}
    section = None
    for line in lines:
        header = re.fullmatch(r"---- (\w+) stdout ----", line)
        if header:
            section = header[1]
        if not line.startswith("frob.ids_oracle/"):
            continue
        fields = line.split()
        if len(fields) != 5 or fields[0] != "frob.ids_oracle/1":
            raise ValueError(f"invalid ids_oracle observation {line!r}")
        _, key, *values = fields
        if key in records or section not in passed or producers.get(key) != section:
            raise ValueError(f"duplicate or misplaced ids_oracle observation {line!r}")
        records[key] = values
    if records.keys() != producers.keys():
        raise ValueError(f"missing observations {sorted(producers.keys() - records.keys())}")

    def count(value: str) -> int:
        if not re.fullmatch(r"0|[1-9][0-9]{0,8}", value):
            raise ValueError(f"invalid ids_oracle count {value!r}")
        return int(value)

    trace, decision, policy = map(count, records["roundtrips"])
    bad_trace, bad_decision, shared = map(count, records["malformed"])
    extra, differences, witness = records["noncanonical"]
    checked, different = count(extra), count(differences)
    if different > checked or shared > bad_trace + bad_decision:
        raise ValueError("more parser disagreements than observations")
    if different:
        if not re.fullmatch(r"(?:TraceId|DecisionId)=\+?[0-9A-Fa-f]{1,33}", witness):
            raise ValueError("missing first noncanonical parser disagreement")
    elif witness != "-":
        raise ValueError("unexpected disagreement with a zero count")
    return trace, decision, policy, bad_trace, bad_decision, checked, shared + different, witness


if __name__ == "__main__":
    try:
        print(*observations(Path(sys.argv[1]).read_text(encoding="utf-8")))
    except (OSError, ValueError) as error:
        sys.exit(f"ids_oracle: {error}")
