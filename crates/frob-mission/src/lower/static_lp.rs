//! Static linear and conic program lowering ([S], `N25a-01`, `N25a-06`).

/// Classification of a lowered static mathematical program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticProgramForm {
    Linear,
    SecondOrderCone,
}
