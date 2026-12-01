#![deny(unsafe_code)]

//! Carried v0.2 known-answer list audit (`crates/frob-conformance/registry/carried_v02.toml`,
//! `N38a-12`, §38.6).
//!
//! Verifies that all twelve items carried forward from the v0.2 known-answer list map to
//! at least one registered KA row, and that every named row exists in the suite being audited.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value};
use frob_core::testkit::registry::Row;

use crate::known_answers::validate::KaError;

/// Canonical workspace-relative path of the v0.2 carried-list mapping.
pub const CARRIED_V02_PATH: &str = "crates/frob-conformance/registry/carried_v02.toml";

/// Expected schema header for `carried_v02.toml`.
pub const CARRIED_V02_SCHEMA: &str = "frob.gauntlet.carried-v02/1";

/// Exact number of carried v0.2 items required by `N38a-12`.
pub const CARRIED_V02_COUNT: usize = 12;

/// One item from the v0.2 known-answer list mapped to its carrying KA rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedItem {
    pub id: String,
    pub title: String,
    pub rows: Vec<String>,
    pub notes: String,
}

/// Complete carried-list mapping file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedV02 {
    pub schema: String,
    pub items: Vec<CarriedItem>,
}

/// Audit report comparing `carried_v02.toml` against a set of KA rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedAuditReport {
    pub item_count: usize,
    pub mapped_count: usize,
    pub unmapped_items: Vec<String>,
    pub missing_row_refs: Vec<(String, String)>,
}

impl CarriedAuditReport {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.item_count == CARRIED_V02_COUNT
            && self.mapped_count == CARRIED_V02_COUNT
            && self.unmapped_items.is_empty()
            && self.missing_row_refs.is_empty()
    }
}

impl CarriedV02 {
    /// Load `carried_v02.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, KaError> {
        let path = root.join(CARRIED_V02_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            KaError::new(
                CARRIED_V02_PATH,
                None,
                None,
                format!("failed reading carried v0.2 list: {e}"),
            )
        })?;
        Self::parse_bytes(&bytes, CARRIED_V02_PATH)
    }

    /// Parse `carried_v02.toml` bytes using the strict `frob_core::registry::toml` subset.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, KaError> {
        let root = toml::parse(bytes)
            .map_err(|e| KaError::new(file, None, None, format!("invalid TOML: {e}")))?;
        let mut top = Fields::new(root, "carried_v02");
        let schema = top
            .require_str("schema")
            .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
        if schema != CARRIED_V02_SCHEMA {
            return Err(top.fail(KaError::new(
                file,
                None,
                None,
                format!("unexpected schema `{schema}` (expected `{CARRIED_V02_SCHEMA}`)"),
            )));
        }
        let raw_items = top
            .require_array("item")
            .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
        top.finish()
            .map_err(|e| KaError::new(file, None, None, e.to_string()))?;

        let mut items = Vec::with_capacity(raw_items.len());
        let mut seen_ids = BTreeSet::new();

        for (idx, sp) in raw_items.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(KaError::new(
                        file,
                        Some(format!("item[{idx}]")),
                        None,
                        format!("expected table, found {}", other.type_name()),
                    ));
                }
            };
            let mut rf = Fields::new(tbl, format!("item[{idx}]"));
            let id = rf
                .require_str("id")
                .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
            if id.trim().is_empty() {
                return Err(rf.fail(KaError::new(
                    file,
                    Some(format!("item[{idx}]")),
                    None,
                    "`id` must be non-empty",
                )));
            }
            if !seen_ids.insert(id.clone()) {
                return Err(rf.fail(KaError::new(
                    file,
                    Some(id.clone()),
                    None,
                    format!("duplicate carried item id `{id}`"),
                )));
            }
            let title = rf
                .require_str("title")
                .map_err(|e| KaError::new(file, Some(id.clone()), None, e.to_string()))?;
            if title.trim().is_empty() {
                return Err(rf.fail(KaError::new(
                    file,
                    Some(id.clone()),
                    None,
                    "`title` must be non-empty",
                )));
            }
            let raw_rows = rf
                .require_array("rows")
                .map_err(|e| KaError::new(file, Some(id.clone()), None, e.to_string()))?;
            let mut rows = Vec::with_capacity(raw_rows.len());
            for rsp in raw_rows {
                match rsp.value {
                    Value::Str(s) => {
                        if s.trim().is_empty() {
                            return Err(rf.fail(KaError::new(
                                file,
                                Some(id.clone()),
                                None,
                                "`rows` contains an empty KA identifier",
                            )));
                        }
                        rows.push(s);
                    }
                    other => {
                        return Err(rf.fail(KaError::new(
                            file,
                            Some(id.clone()),
                            None,
                            format!(
                                "`rows` element expected string, found {}",
                                other.type_name()
                            ),
                        )));
                    }
                }
            }
            let notes = rf
                .opt_str("notes")
                .map_err(|e| KaError::new(file, Some(id.clone()), None, e.to_string()))?
                .unwrap_or_default();
            rf.finish()
                .map_err(|e| KaError::new(file, Some(id.clone()), None, e.to_string()))?;

            items.push(CarriedItem {
                id,
                title,
                rows,
                notes,
            });
        }

        Ok(Self { schema, items })
    }

    /// Audit the carried-list mapping against `suite_rows`.
    ///
    /// When `suite_rows` is `Some(rows)`, verifies both that every item lists at least one KA row
    /// AND that every listed KA row exists in `rows`. When `suite_rows` is `None`, checks only
    /// structural non-empty mapping of all twelve items.
    #[must_use]
    pub fn audit(&self, suite_rows: Option<&[Row]>) -> CarriedAuditReport {
        let known_keys: BTreeSet<&str> = suite_rows
            .map(|rs| {
                rs.iter()
                    .flat_map(|r| {
                        let a = (!r.id.is_empty()).then_some(r.id.as_str());
                        let b = (!r.slug.is_empty()).then_some(r.slug.as_str());
                        a.into_iter().chain(b)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut mapped_count = 0usize;
        let mut unmapped_items = Vec::new();
        let mut missing_row_refs = Vec::new();

        for item in &self.items {
            if item.rows.is_empty() {
                unmapped_items.push(item.id.clone());
                continue;
            }
            let mut item_has_live = false;
            if let Some(_) = suite_rows {
                for ka in &item.rows {
                    if known_keys.contains(ka.as_str()) {
                        item_has_live = true;
                    } else {
                        missing_row_refs.push((item.id.clone(), ka.clone()));
                    }
                }
            } else {
                item_has_live = true;
            }
            if item_has_live {
                mapped_count += 1;
            } else {
                unmapped_items.push(item.id.clone());
            }
        }

        CarriedAuditReport {
            item_count: self.items.len(),
            mapped_count,
            unmapped_items,
            missing_row_refs,
        }
    }
}
