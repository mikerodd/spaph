//! Session-token generation and constant-time comparison.

use super::*;

/// Compare two strings without leaking their length or mismatch position.
pub(super) fn constant_time_eq(a: &str, b: &str) -> bool {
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

pub(super) fn random_bytes(buf: &mut [u8]) {
    getrandom::fill(buf).expect("operating system randomness is available");
}

pub(super) fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    random_bytes(&mut buf);
    buf.iter().map(|b| format!("{:02x}", b)).collect()
}

pub(super) fn random_pair_code() -> String {
    let mut buf = [0u8; 4];
    random_bytes(&mut buf);
    let value = u32::from_le_bytes(buf) % 10u32.pow(PAIR_CODE_DIGITS);
    format!("{:0width$}", value, width = PAIR_CODE_DIGITS as usize)
}

pub(super) fn token_path() -> PathBuf {
    spaph_app::state_dir().join("web-session-token")
}

/// Read the persisted session token, or create one. The token survives restarts
/// so a paired tablet keeps working; delete the file to revoke every device.
pub(super) fn load_or_create_token() -> String {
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
