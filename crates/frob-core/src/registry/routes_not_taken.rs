#![deny(unsafe_code)]

//! Routes-considered-and-not-taken registry loader (`registries/routes_not_taken.toml`,
//! schema `frob.routes-not-taken/1`, `N21c-24`, §21.19, `INV-SPARK-01`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7);
//! pure `std` over `crate::registry::toml`.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::Path;

use crate::registry::toml::{self, Fields, TomlError, Value};

/// Required top-level `schema` value of `registries/routes_not_taken.toml`.
pub const ROUTES_NOT_TAKEN_SCHEMA: &str = "frob.routes-not-taken/1";
/// Repository-relative path of the routes-not-taken registry.
pub const ROUTES_NOT_TAKEN_REL: &str = "registries/routes_not_taken.toml";

/// One `[[route]]` row of `registries/routes_not_taken.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteNotTaken {
    pub id: String,
    pub route: String,
    pub state_as_of: String,
    pub decision: String,
    pub reason: String,
    pub revisit_when: String,
    /// Deny-rule identifier (in `xtask::check_deps::OWNED_RULES`) or `"none"`.
    pub enforced_by: String,
}

/// Loaded `registries/routes_not_taken.toml` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutesNotTakenRegistry {
    pub schema: String,
    pub routes: Vec<RouteNotTaken>,
}

impl RoutesNotTakenRegistry {
    #[must_use]
    pub fn by_id(&self, id: &str) -> Option<&RouteNotTaken> {
        self.routes.iter().find(|r| r.id == id)
    }
}

/// Structured error returned by the routes-not-taken loader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutesError {
    pub path: String,
    pub subject: Option<String>,
    pub message: String,
}

impl RoutesError {
    fn new(path: &str, subject: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            path: path.to_owned(),
            subject: subject.map(str::to_owned),
            message: message.into(),
        }
    }

    fn from_toml(path: &str, subject: Option<&str>, err: &TomlError) -> Self {
        Self::new(path, subject, err.with_path(path))
    }
}

impl fmt::Display for RoutesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.subject {
            Some(s) => write!(f, "{} ({s}): {}", self.path, self.message),
            None => write!(f, "{}: {}", self.path, self.message),
        }
    }
}

impl std::error::Error for RoutesError {}

/// Validate `ROUTE-[A-Z0-9-]+` identifier syntax.
#[must_use]
pub fn is_valid_route_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("ROUTE-") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

/// Load and validate `registries/routes_not_taken.toml` from disk.
pub fn load(path: &Path) -> Result<RoutesNotTakenRegistry, RoutesError> {
    let display = path.display().to_string();
    let src = fs::read_to_string(path).map_err(|e| {
        RoutesError::new(
            &display,
            None,
            format!("failed to read routes_not_taken registry: {e}"),
        )
    })?;
    parse_str(&src, &display)
}

/// Parse and strictly validate a `frob.routes-not-taken/1` TOML string.
pub fn parse_str(src: &str, path: &str) -> Result<RoutesNotTakenRegistry, RoutesError> {
    let root = toml::parse(src.as_bytes()).map_err(|e| RoutesError::from_toml(path, None, &e))?;
    let mut f = Fields::new(root, "routes_not_taken");

    let schema = f
        .require_str("schema")
        .map_err(|e| RoutesError::from_toml(path, None, &e))?;
    if schema != ROUTES_NOT_TAKEN_SCHEMA {
        return Err(RoutesError::new(
            path,
            None,
            format!("expected schema `{ROUTES_NOT_TAKEN_SCHEMA}`, got `{schema}`"),
        ));
    }

    let raw_routes = f
        .require_array("route")
        .map_err(|e| RoutesError::from_toml(path, None, &e))?;
    f.finish()
        .map_err(|e| RoutesError::from_toml(path, None, &e))?;

    let mut routes = Vec::with_capacity(raw_routes.len());
    let mut seen_ids = BTreeSet::new();
    for (idx, item) in raw_routes.into_iter().enumerate() {
        let fallback = format!("route[{idx}]");
        let tbl = match item.value {
            Value::Table(t) => t,
            other => {
                return Err(RoutesError::new(
                    path,
                    Some(&fallback),
                    format!("expected table for [[route]], got {}", other.type_name()),
                ));
            }
        };
        let row = parse_route_row(tbl, path, &fallback)?;
        if !seen_ids.insert(row.id.clone()) {
            return Err(RoutesError::new(
                path,
                Some(&row.id),
                format!("duplicate route id `{}`", row.id),
            ));
        }
        routes.push(row);
    }

    Ok(RoutesNotTakenRegistry { schema, routes })
}

fn require_non_empty(
    f: &mut Fields,
    key: &str,
    path: &str,
    subject: &str,
) -> Result<String, RoutesError> {
    let val = f
        .require_str(key)
        .map_err(|e| RoutesError::from_toml(path, Some(subject), &e))?;
    if val.trim().is_empty() {
        return Err(RoutesError::new(
            path,
            Some(subject),
            format!("`{key}` must be non-empty"),
        ));
    }
    Ok(val)
}

fn parse_route_row(
    tbl: toml::Table,
    path: &str,
    fallback: &str,
) -> Result<RouteNotTaken, RoutesError> {
    let mut f = Fields::new(tbl, fallback);
    let id = f
        .require_str("id")
        .map_err(|e| RoutesError::from_toml(path, Some(fallback), &e))?;
    if !is_valid_route_id(&id) {
        return Err(RoutesError::new(
            path,
            Some(&id),
            format!("invalid route id `{id}` (expected `ROUTE-[A-Z0-9-]+`)"),
        ));
    }
    let route = require_non_empty(&mut f, "route", path, &id)?;
    let state_as_of = require_non_empty(&mut f, "state_as_of", path, &id)?;
    let decision = require_non_empty(&mut f, "decision", path, &id)?;
    let reason = require_non_empty(&mut f, "reason", path, &id)?;
    let revisit_when = require_non_empty(&mut f, "revisit_when", path, &id)?;
    let enforced_by = require_non_empty(&mut f, "enforced_by", path, &id)?;
    f.finish()
        .map_err(|e| RoutesError::from_toml(path, Some(&id), &e))?;
    Ok(RouteNotTaken {
        id,
        route,
        state_as_of,
        decision,
        reason,
        revisit_when,
        enforced_by,
    })
}
