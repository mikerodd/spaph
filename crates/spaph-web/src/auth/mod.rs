//! Web authentication for the tablet/remote UI.
//!
//! The server keeps a long-lived session token and a short pairing code. A
//! browser pairs once by entering the code, then receives an `HttpOnly` cookie
//! that it sends on every API and WebSocket request. The code stays valid for the
//! whole process, so pairing cannot expire during a gig.

use super::ok;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

mod origins;
mod token;

pub use origins::announce;
use origins::{header_str, origin_matches_host};
use token::{constant_time_eq, load_or_create_token, random_pair_code};

#[cfg(test)]
mod tests;

/// Name of the session cookie.
pub const COOKIE_NAME: &str = "spaph_session";
/// A pairing code is 6 digits.
const PAIR_CODE_DIGITS: u32 = 6;
/// Failed pair attempts allowed per window.
const MAX_FAILURES: u32 = 5;
/// Attempt window; after it passes the failure count resets.
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
/// Cookie lifetime: one year, so a tablet stays paired across restarts.
const COOKIE_MAX_AGE: u64 = 365 * 24 * 60 * 60;

/// Why a pairing attempt was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairError {
    WrongCode,
    TooManyAttempts,
}

struct Attempts {
    failures: u32,
    window_start: Instant,
}

/// Process-wide web credentials.
pub struct WebAuth {
    token: String,
    pair_code: String,
    attempts: Mutex<Attempts>,
}

static AUTH: OnceLock<WebAuth> = OnceLock::new();

/// The process web credentials, loaded on first use.
pub fn auth() -> &'static WebAuth {
    AUTH.get_or_init(WebAuth::load)
}

/// The value of `COOKIE_NAME` in a `Cookie` header.
fn cookie_value(header: &str) -> Option<&str> {
    header.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == COOKIE_NAME).then_some(value)
    })
}

impl WebAuth {
    fn load() -> Self {
        Self {
            token: load_or_create_token(),
            pair_code: random_pair_code(),
            attempts: Mutex::new(Attempts {
                failures: 0,
                window_start: Instant::now(),
            }),
        }
    }

    /// The code shown in the console. It is valid until the process exits.
    pub fn pair_code(&self) -> &str {
        &self.pair_code
    }

    /// `Set-Cookie` value for a paired browser.
    pub fn cookie_header(&self) -> String {
        format!(
            "{}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
            COOKIE_NAME, self.token, COOKIE_MAX_AGE
        )
    }

    /// Whether a `Cookie` header carries the session token.
    pub fn valid_cookie(&self, header: Option<&str>) -> bool {
        header
            .and_then(cookie_value)
            .is_some_and(|value| constant_time_eq(value, &self.token))
    }

    /// Whether an `Authorization` header carries `Bearer <token>`.
    pub fn valid_bearer(&self, header: Option<&str>) -> bool {
        header
            .and_then(|h| h.strip_prefix("Bearer "))
            .is_some_and(|value| constant_time_eq(value, &self.token))
    }

    /// Check a pairing code, rate-limiting wrong guesses.
    pub fn check_pair_code(&self, code: &str) -> Result<(), PairError> {
        let now = Instant::now();
        let mut attempts = self.attempts.lock().unwrap();
        if now.duration_since(attempts.window_start) >= FAILURE_WINDOW {
            attempts.failures = 0;
            attempts.window_start = now;
        }
        if attempts.failures >= MAX_FAILURES {
            return Err(PairError::TooManyAttempts);
        }
        if constant_time_eq(code.trim(), &self.pair_code) {
            return Ok(());
        }
        attempts.failures += 1;
        Err(PairError::WrongCode)
    }
}

fn unauthorized(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"ok": false, "error": {"code": "UNAUTHORIZED", "message": message}})),
    )
        .into_response()
}

/// Reject requests whose browser origin is not the host they reached.
pub(super) async fn origin_guard(req: axum::extract::Request, next: Next) -> Response {
    if !origin_matches_host(req.headers()) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"ok": false, "error": {"code": "FORBIDDEN", "message": "origin not allowed"}})),
        )
            .into_response();
    }
    next.run(req).await
}

/// Require the session cookie (browser) or bearer token (scripts).
pub(super) async fn require_auth(req: axum::extract::Request, next: Next) -> Response {
    let auth = auth();
    let allowed = auth.valid_cookie(header_str(req.headers(), header::COOKIE))
        || auth.valid_bearer(header_str(req.headers(), header::AUTHORIZATION));
    if allowed {
        next.run(req).await
    } else {
        unauthorized("pairing required")
    }
}

#[derive(Deserialize)]
pub(super) struct PairReq {
    code: String,
}

/// Exchange the console pairing code for the session cookie.
pub(super) async fn pair(Json(req): Json<PairReq>) -> Response {
    match auth().check_pair_code(&req.code) {
        Ok(()) => {
            let mut res = ok(json!({"paired": true})).into_response();
            if let Ok(value) = HeaderValue::from_str(&auth().cookie_header()) {
                res.headers_mut().insert(header::SET_COOKIE, value);
            }
            res
        }
        Err(PairError::WrongCode) => unauthorized("invalid pairing code"),
        Err(PairError::TooManyAttempts) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"ok": false, "error": {"code": "TOO_MANY_ATTEMPTS", "message": "too many pairing attempts; wait a minute"}})),
        )
            .into_response(),
    }
}

pub(super) fn cors_layer(app: Router) -> Router {
    use axum::middleware::from_fn;
    async fn cors(req: axum::extract::Request, next: Next) -> Response {
        let origin = header_str(req.headers(), header::ORIGIN).map(str::to_string);
        let allowed = origin.is_some() && origin_matches_host(req.headers());
        if req.method() == Method::OPTIONS {
            let mut res = StatusCode::NO_CONTENT.into_response();
            if allowed {
                let h = res.headers_mut();
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_ORIGIN,
                    HeaderValue::from_str(origin.as_deref().unwrap_or("")).unwrap(),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET,POST,PUT,DELETE,OPTIONS"),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static("Content-Type, Authorization"),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                    HeaderValue::from_static("true"),
                );
            }
            return res;
        }
        let mut res = next.run(req).await;
        if allowed {
            let h = res.headers_mut();
            h.insert(header::VARY, HeaderValue::from_static("Origin"));
            if let Ok(value) = HeaderValue::from_str(origin.as_deref().unwrap_or("")) {
                h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
            }
        }
        res
    }
    app.layer(from_fn(cors))
}
