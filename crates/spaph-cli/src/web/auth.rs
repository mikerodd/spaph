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

/// Compare two strings without leaking their length or mismatch position.
fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random_bytes(buf: &mut [u8]) {
    getrandom::fill(buf).expect("operating system randomness is available");
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    random_bytes(&mut buf);
    buf.iter().map(|b| format!("{:02x}", b)).collect()
}

fn random_pair_code() -> String {
    let mut buf = [0u8; 4];
    random_bytes(&mut buf);
    let value = u32::from_le_bytes(buf) % 10u32.pow(PAIR_CODE_DIGITS);
    format!("{:0width$}", value, width = PAIR_CODE_DIGITS as usize)
}

fn token_path() -> PathBuf {
    spaph_app::state_dir().join("web-session-token")
}

/// Read the persisted session token, or create one. The token survives restarts
/// so a paired tablet keeps working; delete the file to revoke every device.
fn load_or_create_token() -> String {
    let path = token_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        let token = text.trim();
        if token.len() >= 32 {
            return token.to_string();
        }
    }
    let token = random_hex(32);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, &token) {
        tracing::warn!(
            "could not persist web session token to {}: {}",
            path.display(),
            e
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    token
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

/// Best-effort LAN address for the pairing URL. Connecting a UDP socket sends
/// no packets; it only asks the routing table which local address would be used.
fn local_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|a| a.ip())
}

/// Print the URL and pairing code to the console.
pub fn announce(port: u16) {
    let code = auth().pair_code();
    match local_ip() {
        Some(ip) => eprintln!("web: http://{}:{}  pairing code: {}", ip, port, code),
        None => eprintln!("web: port {}  pairing code: {}", port, code),
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: header::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The `Host` of an `Origin` header, or the whole value when it has no scheme.
fn origin_host(origin: &str) -> &str {
    origin
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(origin)
}

/// Whether the request's `Origin` (if any) is the same host as `Host`.
fn origin_matches_host(headers: &HeaderMap) -> bool {
    match (
        header_str(headers, header::HOST),
        header_str(headers, header::ORIGIN),
    ) {
        (_, None) => true,
        (Some(host), Some(origin)) => origin_host(origin).eq_ignore_ascii_case(host),
        (None, Some(_)) => false,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_comparison_matches_normal_equality() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "ab"));
        assert!(constant_time_eq("", ""));
    }

    fn test_auth() -> WebAuth {
        WebAuth {
            token: "0123456789abcdef".into(),
            pair_code: "123456".into(),
            attempts: Mutex::new(Attempts {
                failures: 0,
                window_start: Instant::now(),
            }),
        }
    }

    #[test]
    fn cookie_and_bearer_are_checked() {
        let auth = test_auth();
        assert!(auth.valid_cookie(Some("spaph_session=0123456789abcdef")));
        assert!(!auth.valid_cookie(Some("spaph_session=wrong")));
        assert!(!auth.valid_cookie(None));
        assert!(auth.valid_bearer(Some("Bearer 0123456789abcdef")));
        assert!(!auth.valid_bearer(Some("Bearer wrong")));
        assert!(!auth.valid_bearer(Some("0123456789abcdef")));
    }

    #[test]
    fn pairing_code_is_rate_limited() {
        let auth = test_auth();
        for _ in 0..MAX_FAILURES {
            assert_eq!(auth.check_pair_code("000000"), Err(PairError::WrongCode));
        }
        assert_eq!(
            auth.check_pair_code("123456"),
            Err(PairError::TooManyAttempts)
        );
    }

    #[test]
    fn correct_pairing_code_is_accepted() {
        assert_eq!(test_auth().check_pair_code("123456"), Ok(()));
    }

    #[test]
    fn cookie_header_is_parsed() {
        assert_eq!(
            cookie_value("a=1; spaph_session=deadbeef; b=2"),
            Some("deadbeef")
        );
        assert_eq!(cookie_value("spaph_session=x"), Some("x"));
        assert_eq!(cookie_value("other=1"), None);
        assert_eq!(cookie_value(""), None);
    }
}
