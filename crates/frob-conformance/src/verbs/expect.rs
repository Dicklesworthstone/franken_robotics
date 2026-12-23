#![deny(unsafe_code)]

//! Independent table-driven expectation calculator for NJL-01's two derivation tables
//! (kinds table + 16-arm variation table) (`NJL-02` AC10).
//!
//! Shares zero code with `frob-verbs/src/registry/derive.rs` so a generator defect cannot
//! hide behind the same code path; verified against `VerbEntry::common_properties()` and
//! `all_refusals()` on every committed row by `tests/verbs_harness.rs::expectation_equals_derivation`.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};

use frob_core::json::{Json, Limits, admit};
use frob_core::registry::refusals::RefusalRegistry;

use super::{AdmissionCheckSpec, ParamSpec, RegistryDoc, VerbKind, VerbRow};

/// Expected `x-frob-key` rule on `idempotency_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpectedKeyRule {
    Required,
    Optional,
}

impl ExpectedKeyRule {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Optional => "optional",
        }
    }
}

/// One expected common input property in NJL-01's fixed derivation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedCommonProperty {
    pub name: &'static str,
    pub cli_flag: &'static str,
    pub key_rule: Option<ExpectedKeyRule>,
    pub on_default: bool,
    pub actions: Vec<String>,
}

/// Expected MCP annotations derived independently from a verb row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExpectedAnnotations {
    pub read_only: bool,
    pub idempotent: bool,
    pub destructive: bool,
    pub open_world_hint: bool,
}

/// Complete independent expectation for one verb row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedVerbSpec {
    pub common_properties: Vec<ExpectedCommonProperty>,
    pub refusals: Vec<u16>,
    pub tags: Vec<String>,
    pub annotations: ExpectedAnnotations,
    pub max_description_chars: usize,
}

/// Report-surface / artifact-reader refusal codes (NJL-01 variation arm 15).
pub const REPORT_READER_REFUSALS: &[u16] = &[814, 816, 819, 873, 889, 895, 897];

/// Maximum permitted MCP tool description length (`RL-11`).
pub const MAX_DESCRIPTION_CHARS: usize = 800;

/// Derive a served tool from the full registry, even for a single-family parity check.
#[must_use]
pub fn expect_registered_verb(
    row: &VerbRow,
    raw_input_schema: &str,
    refusals: &RefusalRegistry,
    doc: &RegistryDoc,
) -> ExpectedVerbSpec {
    let checks = doc.admission_checks_for(&row.name);
    if row.task_clusters != ["base"] {
        return expect_verb(row, raw_input_schema, refusals, &checks);
    }
    // A base tool also carries each task tag in the independent registry.
    let tasks: BTreeSet<_> = doc
        .declared_tasks
        .iter()
        .chain(doc.rows.iter().flat_map(|member| &member.task_clusters))
        .filter(|name| name.as_str() != "base")
        .collect();
    let mut served = row.clone();
    served.task_clusters.extend(tasks.into_iter().cloned());
    expect_verb(&served, raw_input_schema, refusals, &checks)
}

/// Compute the complete independent expectation for `row` given its raw input schema JSON,
/// active refusal registry, and any guarding `[[admission_check]]` rows.
#[must_use]
pub fn expect_verb(
    row: &VerbRow,
    raw_input_schema: &str,
    refusals: &RefusalRegistry,
    admission_checks: &[&AdmissionCheckSpec],
) -> ExpectedVerbSpec {
    ExpectedVerbSpec {
        common_properties: expected_common_properties(row, admission_checks),
        refusals: expected_refusals(row, raw_input_schema, refusals, admission_checks),
        tags: expected_tags(row),
        annotations: expected_annotations(row),
        max_description_chars: MAX_DESCRIPTION_CHARS,
    }
}

struct ScopeTracker {
    on_default: bool,
    actions: Vec<String>,
}

impl ScopeTracker {
    const fn new() -> Self {
        Self {
            on_default: false,
            actions: Vec::new(),
        }
    }

    fn record(&mut self, action: Option<&str>) {
        match action {
            None => self.on_default = true,
            Some(a) => {
                if !self.actions.iter().any(|x| x == a) {
                    self.actions.push(a.to_owned());
                }
            }
        }
    }

    fn is_active(&self) -> bool {
        self.on_default || !self.actions.is_empty()
    }
}

/// Compute expected common properties in NJL-01's exact fixed order:
/// 1. Kind table (`run`: 6 props; `mutate`: 2 props)
/// 2. Variations 1–5 (`paginated`, `estimable`, `key_optional`, `actions`)
/// 3. Later variation arms 10–16 when their fields/tables exist on the row
#[must_use]
pub fn expected_common_properties(
    row: &VerbRow,
    admission_checks: &[&AdmissionCheckSpec],
) -> Vec<ExpectedCommonProperty> {
    let mut sync_wait = ScopeTracker::new();
    let mut idempotency_key = ScopeTracker::new();
    let mut budget = ScopeTracker::new();
    let mut estimate_only = ScopeTracker::new();
    let mut on_cancel = ScopeTracker::new();
    let mut envelope_scope = ScopeTracker::new();
    let mut expected_parent = ScopeTracker::new();
    let mut cursor = ScopeTracker::new();
    let mut limit = ScopeTracker::new();
    let mut follow = ScopeTracker::new();

    let mut apply_kind = |kind: VerbKind, paginated: bool, act: Option<&str>| {
        match kind {
            VerbKind::Run => {
                sync_wait.record(act);
                idempotency_key.record(act);
                budget.record(act);
                estimate_only.record(act);
                on_cancel.record(act);
                envelope_scope.record(act);
            }
            VerbKind::Mutate => {
                idempotency_key.record(act);
                expected_parent.record(act);
            }
            VerbKind::Read => {
                if paginated {
                    cursor.record(act);
                    limit.record(act);
                    follow.record(act);
                }
            }
            VerbKind::Admin => {}
        }
        if kind != VerbKind::Run && row.estimable {
            estimate_only.record(act);
        }
    };

    apply_kind(row.kind, row.paginated, None);
    for a in &row.actions {
        apply_kind(a.kind, a.paginated, Some(a.name.as_str()));
    }

    let key_rule = if row.key_optional {
        ExpectedKeyRule::Optional
    } else {
        ExpectedKeyRule::Required
    };

    let mut props = Vec::new();
    let push_scoped = |out: &mut Vec<ExpectedCommonProperty>,
                       name: &'static str,
                       cli_flag: &'static str,
                       rule: Option<ExpectedKeyRule>,
                       scope: ScopeTracker| {
        if scope.is_active() {
            out.push(ExpectedCommonProperty {
                name,
                cli_flag,
                key_rule: rule,
                on_default: scope.on_default,
                actions: scope.actions,
            });
        }
    };

    // Fixed order: 6 run properties, then mutate's expected_parent, then paginated read, then action.
    push_scoped(
        &mut props,
        "sync_wait_ms",
        "--sync-wait-ms",
        None,
        sync_wait,
    );
    push_scoped(
        &mut props,
        "idempotency_key",
        "--key",
        Some(key_rule),
        idempotency_key,
    );
    push_scoped(&mut props, "budget", "--budget", None, budget);
    push_scoped(
        &mut props,
        "estimate_only",
        "--estimate",
        None,
        estimate_only,
    );
    push_scoped(&mut props, "on_cancel", "--on-cancel", None, on_cancel);
    push_scoped(
        &mut props,
        "envelope_scope",
        "--envelope-scope",
        None,
        envelope_scope,
    );
    push_scoped(
        &mut props,
        "expected_parent",
        "--expected-parent",
        None,
        expected_parent,
    );
    push_scoped(&mut props, "cursor", "--cursor", None, cursor);
    push_scoped(&mut props, "limit", "--limit", None, limit);
    push_scoped(&mut props, "follow", "--follow", None, follow);

    if !row.actions.is_empty() {
        props.push(ExpectedCommonProperty {
            name: "action",
            cli_flag: "--action",
            key_rule: None,
            on_default: true,
            actions: row.actions.iter().map(|a| a.name.clone()).collect(),
        });
    }

    // Later NJL-01 variation arms (10..16): active only once their field/table appears in the registry.
    let all_actions: Vec<String> = row.actions.iter().map(|a| a.name.clone()).collect();
    if row.loop_override {
        props.push(ExpectedCommonProperty {
            name: "override",
            cli_flag: "--override",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
        props.push(ExpectedCommonProperty {
            name: "override_reason",
            cli_flag: "--override-reason",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
    }
    if row.from_proposal {
        props.push(ExpectedCommonProperty {
            name: "from_proposal",
            cli_flag: "--from-proposal",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
    }
    if row.machine {
        props.push(ExpectedCommonProperty {
            name: "machine",
            cli_flag: "--machine",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
    }
    if !row.engines.is_empty() {
        props.push(ExpectedCommonProperty {
            name: "engine",
            cli_flag: "--engine",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
    }
    if row.memo {
        props.push(ExpectedCommonProperty {
            name: "no_memo",
            cli_flag: "--no-memo",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
    }
    if !admission_checks.is_empty() {
        props.push(ExpectedCommonProperty {
            name: "admission_checks",
            cli_flag: "--admission-checks",
            key_rule: None,
            on_default: true,
            actions: all_actions.clone(),
        });
        props.push(ExpectedCommonProperty {
            name: "diagnostic_override",
            cli_flag: "--diagnostic-override",
            key_rule: None,
            on_default: true,
            actions: all_actions,
        });
    }

    props
}

/// Compute expected sorted, deduplicated full refusal list (never containing `990`).
#[must_use]
pub fn expected_refusals(
    row: &VerbRow,
    raw_input_schema: &str,
    refusals: &RefusalRegistry,
    admission_checks: &[&AdmissionCheckSpec],
) -> Vec<u16> {
    let mut codes = BTreeSet::new();

    // 1. Chapter refusals declared directly on the row.
    for &c in &row.refusals {
        codes.insert(c);
    }

    // 2. Kind-appended refusals for default action and each named action (arms 1, 3, 5).
    let mut append_for_kind = |kind: VerbKind, paginated: bool| {
        match kind {
            VerbKind::Read | VerbKind::Admin => {
                codes.extend([720, 723, 724, 802]);
            }
            VerbKind::Run => {
                codes.extend([701, 702, 703, 704, 720, 723, 724, 761, 802, 803]);
                if !row.key_optional {
                    codes.insert(805);
                }
            }
            VerbKind::Mutate => {
                codes.extend([720, 723, 724, 725, 802, 803, 804]);
                if !row.key_optional {
                    codes.insert(805);
                }
            }
        }
        if kind == VerbKind::Read && paginated {
            codes.extend([806, 807]);
        }
    };

    append_for_kind(row.kind, row.paginated);
    for a in &row.actions {
        append_for_kind(a.kind, a.paginated);
    }

    // 3. Arm 4: int53 input anywhere in generated input schema (sync_wait_ms, limit, or row schema).
    let kind_has_int53 =
        |k: VerbKind, pag: bool| k == VerbKind::Run || (k == VerbKind::Read && pag);
    let schema_has_int53 = kind_has_int53(row.kind, row.paginated)
        || row
            .actions
            .iter()
            .any(|a| kind_has_int53(a.kind, a.paginated))
        || input_schema_contains_int53(raw_input_schema);
    if schema_has_int53 {
        codes.insert(808);
    }

    // 4. Arm 6: needs_groups -> 790.
    if !row.needs_groups.is_empty() {
        codes.insert(790);
    }

    // 5. Arms 7, 8, 9: params-driven codes (891, 892, 893, plus 734 & 828 when in refusal registry).
    let mut takes_path = false;
    for spec in row.params.values() {
        match spec {
            ParamSpec::ArtifactInput(_) => {
                codes.insert(891);
                takes_path = true;
            }
            ParamSpec::ArtifactRef(_) => {
                codes.insert(891);
            }
            ParamSpec::ArtifactIdentity(_) => {
                codes.insert(891);
                codes.insert(892);
                takes_path = true;
            }
            ParamSpec::ForeignFile => {
                codes.insert(893);
                takes_path = true;
            }
        }
    }
    if takes_path {
        for c in [734u16, 828u16] {
            let token = format!("FROB-REF-{c}");
            if refusals.lookup(&token, "verbs::expect").is_ok() {
                codes.insert(c);
            }
        }
    }

    // 6. Arm 11: from_proposal -> 804.
    if row.from_proposal {
        codes.insert(804);
    }

    // 7. Arms 12, 13: machine & engine refusal lists when populated.
    if row.machine {
        codes.extend(row.machine_refusals.iter().copied());
    }
    if !row.engines.is_empty() {
        codes.extend(row.engine_refusals.iter().copied());
    }

    // 8. Arm 15: report surface or artifact reader.
    if row.reports || row.artifact_reader {
        codes.extend(REPORT_READER_REFUSALS.iter().copied());
    }

    // 9. Arm 16: guarding admission checks.
    for chk in admission_checks {
        codes.extend(chk.refusals.iter().copied());
    }

    // Rule: 990 is NEVER in a verb's refusal list.
    codes.remove(&990);
    codes.into_iter().collect()
}

/// Independent recursive JSON Schema scan for any `int53` property at any depth (arm 4).
#[must_use]
pub fn input_schema_contains_int53(raw_json: &str) -> bool {
    let Ok(adm) = admit(raw_json.as_bytes(), &Limits::default()) else {
        return false;
    };
    scan_json_for_int53(adm.value())
}

fn scan_json_for_int53(node: &Json<'_>) -> bool {
    let Some(members) = node.as_object() else {
        return false;
    };
    // Explicit integer representation annotation.
    if let Some(tag) = node.get("x-frob-int-type").and_then(|v| v.as_str()) {
        return !matches!(tag, "u64str" | "i64str");
    }
    if let Some(r) = node.get("$ref").and_then(|v| v.as_str())
        && r.contains("int53")
    {
        return true;
    }
    if let Some(ty) = node.get("type") {
        let is_int = |s: &str| {
            !matches!(
                s,
                "string" | "boolean" | "number" | "object" | "array" | "null"
            )
        };
        if let Some(s) = ty.as_str() {
            if is_int(s) {
                return true;
            }
        } else if let Some(arr) = ty.as_array()
            && arr.iter().any(|item| item.as_str().is_some_and(is_int))
        {
            return true;
        }
    }
    for m in members {
        match m.name.as_str() {
            "properties" | "patternProperties" | "$defs" => {
                if let Some(dict) = m.value.as_object()
                    && dict.iter().any(|entry| scan_json_for_int53(&entry.value))
                {
                    return true;
                }
            }
            "items" | "additionalProperties" | "propertyNames" | "not" | "if" | "then" | "else" => {
                if scan_json_for_int53(&m.value) {
                    return true;
                }
            }
            "allOf" | "anyOf" | "oneOf" | "prefixItems" => {
                if let Some(arr) = m.value.as_array()
                    && arr.iter().any(|el| scan_json_for_int53(&el.value))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Independent MCP tag derivation (`cluster:<c>`, `kind:<k>` sorted unique, `task:<t>`, `tier:<S|F|M>`).
#[must_use]
pub fn expected_tags(row: &VerbRow) -> Vec<String> {
    let mut tags = vec![format!("cluster:{}", row.cluster)];
    let mut kinds = BTreeSet::new();
    kinds.insert(row.kind.as_str());
    for a in &row.actions {
        kinds.insert(a.kind.as_str());
    }
    for k in kinds {
        tags.push(format!("kind:{k}"));
    }
    let mut seen_tc = BTreeSet::new();
    for tc in &row.task_clusters {
        if seen_tc.insert(tc.as_str()) {
            tags.push(format!("task:{tc}"));
        }
    }
    tags.push(format!("tier:{}", row.tier.as_str()));
    tags
}

/// Independent MCP annotations derivation (`read_only`, `idempotent`, `destructive`, `open_world_hint`).
#[must_use]
pub fn expected_annotations(row: &VerbRow) -> ExpectedAnnotations {
    let read_only =
        row.kind == VerbKind::Read && row.actions.iter().all(|a| a.kind == VerbKind::Read);
    let has_run_or_mutate = matches!(row.kind, VerbKind::Run | VerbKind::Mutate)
        || row
            .actions
            .iter()
            .any(|a| matches!(a.kind, VerbKind::Run | VerbKind::Mutate));
    let idempotent = row.idempotent && !has_run_or_mutate;
    let destructive = row.effective_destructive()
        || row
            .actions
            .iter()
            .any(|a| a.kind == VerbKind::Admin && a.destructive);
    ExpectedAnnotations {
        read_only,
        idempotent,
        destructive,
        open_world_hint: false,
    }
}

/// Build an index `property_name -> ExpectedCommonProperty` for fast schema diffs.
#[must_use]
pub fn common_property_map(
    props: &[ExpectedCommonProperty],
) -> BTreeMap<&'static str, &ExpectedCommonProperty> {
    props.iter().map(|p| (p.name, p)).collect()
}
