use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    #[error("{message}")]
    Validation { code: &'static str, message: String },

    #[error("unbalanced entry for {currency}: debits={debit_cents} credits={credit_cents}")]
    UnbalancedEntry {
        currency: String,
        debit_cents: i64,
        credit_cents: i64,
    },

    #[error("integer overflow while summing currency {currency}")]
    IntegerOverflow { currency: String },

    #[error("invalid request: {0}")]
    InvalidInput(String),
}

impl DomainError {
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Validation { code, .. } => code,
            Self::UnbalancedEntry { .. } => "UNBALANCED_ENTRY",
            Self::IntegerOverflow { .. } => "INTEGER_OVERFLOW",
            Self::InvalidInput(_) => "INVALID_INPUT",
        }
    }
}
