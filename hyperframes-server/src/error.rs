use std::fmt;

use hyperframes_bridge::BridgeError;
use serde::Serialize;

/// A failure with a stable machine code and, where one is known, the next step to take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HfError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl HfError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), hint: None }
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl fmt::Display for HfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for HfError {}

impl From<BridgeError> for HfError {
    fn from(e: BridgeError) -> Self {
        Self::new(e.code, e.message)
    }
}
