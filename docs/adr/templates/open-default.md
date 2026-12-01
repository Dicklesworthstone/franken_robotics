# ADR-{{ID}}-{{EXIT}}-default: Fail-Closed Default Taken for `{{ID}}` at `{{EXIT}}`

> **Template (`N41-03`, §42.1).**
> Recorded by the milestone exit reviewer via
> `cargo run -p frob-conformance --example open_questions -- default <id> --exit <Mn>`.
> Never taken silently or automatically. A later answer does not rewrite history:
> this default ADR remains on record, any later decision is a new ADR that supersedes
> it from its date, and gates recorded under this default keep their records.

## Metadata

- **Open question:** `{{ID}}`
- **Owner:** {{OWNER}}
- **Milestone exit:** `{{EXIT}}`
- **Deadline:** `{{DEADLINE}}`
- **Status recorded:** `defaulted`
- **Default effect:** `{{DEFAULT_EFFECT}}`
- **Decision bead:** `{{DECISION_BEAD}}`

## Question

{{QUESTION}}

## Fail-Closed Default Taken

{{DEFAULT_TEXT}}

## Capability or Claim Removed

- **Capability or claim removed:** {{REMOVED_CAPABILITY}}
- **Label results must now carry:** {{RESULT_LABEL}}

## Gates Affected

- **Gates recorded `not run` or run in their variant because of this default:** {{GATES_AFFECTED}}

## Per-Row Obligations Remaining at Default

{{PER_ROW_OBLIGATIONS}}

## Supersession Rule

A later answer does not rewrite history: this default ADR stays in the repository,
a new ADR supersedes it from its recorded date, and every gate or milestone exit
recorded under this default keeps its record unchanged.
