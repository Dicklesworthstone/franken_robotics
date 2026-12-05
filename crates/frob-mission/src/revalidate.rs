//! Incremental mission revalidation under design or world edits (`N25a-01`, `N25a-13`, `BD-292`).

/// Policy controlling which cell proof obligations must be re-checked after an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevalidationScope {
    TouchedObligationsOnly,
    FullQuery,
}
