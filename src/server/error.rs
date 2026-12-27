//! What can go wrong, and how that is told.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub enum AppError {
    Bad(String),
    Unauthorized,
    Forbidden(String),
    NotFound,
    Conflict(String),
    TooMany(String),
    /// The database is still held by something else.
    Busy,
    /// Something the person has to do first, with a word that programs understand.
    Need(&'static str, String),
    Internal(String),
}

pub type ApiResult<T> = Result<T, AppError>;

impl AppError {
    pub fn bad(m: impl Into<String>) -> Self {
        AppError::Bad(m.into())
    }
    pub fn no(m: impl Into<String>) -> Self {
        AppError::Forbidden(m.into())
    }
    pub fn message(&self) -> String {
        match self {
            AppError::Bad(m) | AppError::Conflict(m) | AppError::TooMany(m) | AppError::Need(_, m) | AppError::Forbidden(m) => m.clone(),
            AppError::Unauthorized => "Not signed in".into(),
            AppError::NotFound => "Not found".into(),
            AppError::Busy => "pintu is busy right now. Try again in a moment".into(),
            AppError::Internal(_) => "Something went wrong".into(),
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::Internal(m) => write!(f, "internal error: {m}"),
            o => f.write_str(&o.message()),
        }
    }
}
impl std::error::Error for AppError {}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        if let AppError::Internal(m) = &self {
            tracing::error!("{m}");
        }
        let (status, code) = match &self {
            AppError::Bad(_) => (StatusCode::BAD_REQUEST, ""),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, ""),
            AppError::Forbidden(_) => (StatusCode::FORBIDDEN, ""),
            AppError::NotFound => (StatusCode::NOT_FOUND, ""),
            AppError::Conflict(_) => (StatusCode::CONFLICT, ""),
            AppError::TooMany(_) => (StatusCode::TOO_MANY_REQUESTS, ""),
            AppError::Busy => (StatusCode::SERVICE_UNAVAILABLE, ""),
            AppError::Need(c, _) => (StatusCode::FORBIDDEN, *c),
            AppError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, ""),
        };
        (status, Json(json!({ "error": self.message(), "code": code }))).into_response()
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        match &e {
            rusqlite::Error::QueryReturnedNoRows => AppError::NotFound,
            rusqlite::Error::SqliteFailure(x, what) if x.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => {
                let name = what.as_ref().is_some_and(|w| w.ends_with(".name"));
                AppError::Conflict(if name { "There is already one with this name" } else { "That already exists" }.into())
            }
            rusqlite::Error::SqliteFailure(x, _) if matches!(x.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => AppError::Busy,
            _ => AppError::Internal(e.to_string()),
        }
    }
}
impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}
