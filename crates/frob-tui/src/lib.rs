#![forbid(unsafe_code)]

//! Deterministic terminal dashboard frame model, ANSI escape sanitizer,
//! GalaxyBrain pane renderer, and `NoAuthorization` banner (§32, `BD-300`).
//!
//! Determinism class `D0`; zero `unsafe`; zero stdout/stderr printing (rule L-7).

pub mod dashboard;

pub use dashboard::{
    DashboardModel, GateRow, RenderError, RenderedFrame, render_dashboard, sanitize_terminal_text,
};
