//! Request and response bodies of `/api/v1`.

mod account;
mod candidate;
mod interview;
mod practice;
mod session;
mod workspace;

pub use account::*;
pub use candidate::*;
pub use interview::*;
pub use practice::*;
pub use session::*;
pub use workspace::*;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ValidationErrors;

/// One page of a list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self { items: Vec::new(), total: 0 }
    }
}

/// The body of every error response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorDetail {
    /// Stable, machine-readable code such as `not_found`.
    pub code: String,
    /// A sentence that can be shown to the user.
    pub message: String,
    /// Problems by field name, for validation errors.
    #[serde(default, skip_serializing_if = "ValidationErrors::is_empty")]
    pub fields: ValidationErrors,
}
