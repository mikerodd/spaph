use super::token::constant_time_eq;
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
