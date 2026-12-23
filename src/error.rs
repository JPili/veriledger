use axum::http::StatusCode;
use serde::Serialize;
use thiserror::Error;
use tonic::Status;
use veriledger_core::error::DomainError;

#[derive(Debug, Error)]
pub enum LedgerError {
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

    #[error("idempotency key '{idempotency_key}' already used with a different payload")]
    IdempotencyConflict { idempotency_key: String },

    #[error("tamper simulation is active; restore clean state before writing new entries")]
    TamperActive,

    #[error("ledger is empty; append an entry before simulating tamper")]
    EmptyLedger,

    #[error("not found: {0}")]
    NotFound(String),

    #[error("service warming up during phase '{phase}'")]
    WarmingUp { phase: String },

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("invalid request: {0}")]
    InvalidInput(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("kafka error: {0}")]
    Kafka(String),
}

#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
    pub trace_id: String,
}

impl LedgerError {
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Validation { code, .. } => code,
            Self::UnbalancedEntry { .. } => "UNBALANCED_ENTRY",
            Self::IntegerOverflow { .. } => "INTEGER_OVERFLOW",
            Self::IdempotencyConflict { .. } => "IDEMPOTENCY_CONFLICT",
            Self::TamperActive => "TAMPER_ACTIVE",
            Self::EmptyLedger => "EMPTY_LEDGER",
            Self::NotFound(_) => "NOT_FOUND",
            Self::WarmingUp { .. } => "WARMING_UP",
            Self::Unauthorized(_) => "UNAUTHORIZED",
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::Storage(_) => "STORAGE_ERROR",
            Self::Kafka(_) => "KAFKA_ERROR",
        }
    }

    pub fn http_status(&self) -> StatusCode {
        match self {
            Self::Validation { .. }
            | Self::UnbalancedEntry { .. }
            | Self::IntegerOverflow { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            Self::IdempotencyConflict { .. } | Self::TamperActive | Self::EmptyLedger => {
                StatusCode::CONFLICT
            }
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::WarmingUp { .. } => StatusCode::ACCEPTED,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::InvalidInput(_) => StatusCode::BAD_REQUEST,
            Self::Storage(_) | Self::Kafka(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn to_tonic_status(&self) -> Status {
        match self {
            Self::Validation { .. }
            | Self::UnbalancedEntry { .. }
            | Self::IntegerOverflow { .. }
            | Self::InvalidInput(_) => Status::invalid_argument(self.to_string()),
            Self::IdempotencyConflict { .. } | Self::TamperActive | Self::EmptyLedger => {
                Status::failed_precondition(self.to_string())
            }
            Self::NotFound(_) => Status::not_found(self.to_string()),
            Self::WarmingUp { .. } => Status::unavailable(self.to_string()),
            Self::Unauthorized(_) => Status::unauthenticated(self.to_string()),
            Self::Storage(_) | Self::Kafka(_) => Status::internal(self.to_string()),
        }
    }

    pub fn to_envelope(&self, trace_id: impl Into<String>) -> ErrorEnvelope {
        ErrorEnvelope {
            error: ErrorBody {
                code: self.error_code(),
                message: self.to_string(),
                details: None,
            },
            trace_id: trace_id.into(),
        }
    }
}

impl From<DomainError> for LedgerError {
    fn from(err: DomainError) -> Self {
        match err {
            DomainError::Validation { code, message } => Self::Validation { code, message },
            DomainError::UnbalancedEntry {
                currency,
                debit_cents,
                credit_cents,
            } => Self::UnbalancedEntry {
                currency,
                debit_cents,
                credit_cents,
            },
            DomainError::IntegerOverflow { currency } => Self::IntegerOverflow { currency },
            DomainError::InvalidInput(msg) => Self::InvalidInput(msg),
        }
    }
}
