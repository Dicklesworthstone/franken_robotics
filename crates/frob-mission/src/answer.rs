//! Public mission answer artifacts (`a:...`), partition invariants, and withdrawals (`N25a-01`, `N25a-05`).

use frob_core::auth::NoAuthorization;

/// Base public metadata attached to every mission answer (`INV-AUGUR-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnswerEnvelope {
    pub authorization: NoAuthorization,
}

impl Default for AnswerEnvelope {
    fn default() -> Self {
        Self {
            authorization: NoAuthorization::new(),
        }
    }
}
