//! Version-1 contract violation type.
//!
//! Each variant names the cause of a rejected value. Every variant carries the
//! dotted path of the offending value.

/// A value that does not satisfy the version-1 contract.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ContractError {
    /// Text is not valid JSON, or a value cannot be encoded as JSON.
    #[error("{path}: invalid JSON: {message}")]
    Json {
        /// Dotted path of the value that failed to parse.
        path: String,
        /// Parser or encoder message.
        message: String,
    },
    /// A size, depth, count, or duration is above its fixed limit.
    #[error("{path}: {what} exceeds the limit of {max}")]
    Limit {
        /// Dotted path of the oversized value.
        path: String,
        /// Quantity that is bounded.
        what: &'static str,
        /// Largest allowed value.
        max: u64,
    },
    /// A number or identifier lies outside its allowed domain.
    #[error("{path}: {rule}")]
    Range {
        /// Dotted path of the value.
        path: String,
        /// Rule the value breaks.
        rule: &'static str,
    },
    /// A required value or companion field is absent.
    #[error("{path}: {rule}")]
    Missing {
        /// Dotted path of the value that needs the missing part.
        path: String,
        /// Rule the value breaks.
        rule: &'static str,
    },
    /// Two values repeat, disagree, or refer to state that does not exist.
    #[error("{path}: {rule}")]
    Conflict {
        /// Dotted path of the value.
        path: String,
        /// Rule the value breaks.
        rule: &'static str,
    },
    /// A string does not match the required syntax.
    #[error("{path}: {rule}")]
    Syntax {
        /// Dotted path of the value.
        path: String,
        /// Rule the value breaks.
        rule: &'static str,
    },
}

impl ContractError {
    /// Build a JSON parse or encode failure.
    pub(crate) fn json(path: &str, message: impl Into<String>) -> Self {
        Self::Json {
            path: path.to_owned(),
            message: message.into(),
        }
    }

    /// Build a bounded-size failure.
    pub(crate) fn limit(path: &str, what: &'static str, max: u64) -> Self {
        Self::Limit {
            path: path.to_owned(),
            what,
            max,
        }
    }

    /// Build an out-of-domain failure.
    pub(crate) fn range(path: &str, rule: &'static str) -> Self {
        Self::Range {
            path: path.to_owned(),
            rule,
        }
    }

    /// Build a missing-value failure.
    pub(crate) fn missing(path: &str, rule: &'static str) -> Self {
        Self::Missing {
            path: path.to_owned(),
            rule,
        }
    }

    /// Build a repeated or inconsistent value failure.
    pub(crate) fn conflict(path: &str, rule: &'static str) -> Self {
        Self::Conflict {
            path: path.to_owned(),
            rule,
        }
    }

    /// Build a malformed-text failure.
    pub(crate) fn syntax(path: &str, rule: &'static str) -> Self {
        Self::Syntax {
            path: path.to_owned(),
            rule,
        }
    }
}
