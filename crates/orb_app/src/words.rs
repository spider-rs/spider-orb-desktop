//! The words and numbers the window shows for a session. No window code.

use std::time::SystemTime;

use orb_core::{LogKind, OrbError, SessionSnapshot, SessionState};

use crate::address;

pub const APP_NAME: &str = "Spider Orb";

/// One word for where a session is in its life.
pub fn state_word(state: &SessionState) -> &'static str {
    match state {
        SessionState::Connecting => "Connecting",
        SessionState::Loading => "Loading",
        SessionState::Ready => "Ready",
        SessionState::Closed => "Ended",
        SessionState::Failed(_) => "Failed",
    }
}

/// What a session is called in the list: the page's title, else its host, else a
/// plain name while nothing has loaded.
pub fn row_title(session: &SessionSnapshot) -> String {
    let title = session.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    let url = session.url.trim();
    if !url.is_empty() && url != "about:blank" {
        return address::host(url).to_owned();
    }
    "New session".to_owned()
}

/// A credit count with at most two decimals and no trailing zeros.
pub fn credits(amount: f64) -> String {
    if !amount.is_finite() {
        return "0".to_owned();
    }
    let text = format!("{amount:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let (sign, digits) = whole
        .strip_prefix('-')
        .map_or(("", whole), |digits| ("-", digits));
    let mut grouped = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if part.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{part}")
    }
}

/// The credits left on the account, as the selected session last heard, else as any
/// other session did.
pub fn credits_left(sessions: &[SessionSnapshot], selected: Option<usize>) -> Option<f64> {
    selected
        .and_then(|at| sessions.get(at)?.credits_left)
        .or_else(|| sessions.iter().rev().find_map(|s| s.credits_left))
}

/// True when a session failed because the service refused the key. The core gives a
/// failure as text only, so this compares against the text of that one error.
pub fn is_auth_failure(state: &SessionState) -> bool {
    matches!(state, SessionState::Failed(reason) if *reason == OrbError::Auth.to_string())
}

/// How long after the session opened a log line was written, as `m:ss`.
pub fn log_time(opened_at: SystemTime, at: SystemTime) -> String {
    let seconds = at
        .duration_since(opened_at)
        .map_or(0, |elapsed| elapsed.as_secs());
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// A short label for what a log line is about.
pub fn log_kind(kind: LogKind) -> &'static str {
    match kind {
        LogKind::Info => "info",
        LogKind::Navigation => "page",
        LogKind::Captcha => "captcha",
        LogKind::Stealth => "stealth",
        LogKind::Retry => "retry",
        LogKind::Metering => "credits",
        LogKind::Recording => "recording",
        LogKind::Error => "error",
    }
}

/// The start of a long text, cut at a character, with a note of how much was left
/// out. Short text comes back whole.
pub fn preview(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n\n{} more characters. Copy gives all of it.",
        &text[..end],
        credits(text[end..].chars().count() as f64)
    )
}

#[cfg(test)]
pub mod tests {
    use std::time::Duration;

    use orb_core::{SessionId, SessionOptions};

    use super::*;

    /// A session as the core would report it, made up for a test.
    pub fn fake(id: u64, state: SessionState) -> SessionSnapshot {
        SessionSnapshot {
            id: SessionId(id),
            state,
            url: String::new(),
            title: String::new(),
            browser: "chrome".into(),
            stealth_level: 0,
            credits_used: None,
            credits_left: None,
            options: SessionOptions::default(),
            opened_at: SystemTime::UNIX_EPOCH,
            live: false,
            frame_seq: 0,
        }
    }

    #[test]
    fn a_row_is_named_by_title_then_host() {
        let mut session = fake(1, SessionState::Connecting);
        assert_eq!(row_title(&session), "New session");
        session.url = "about:blank".into();
        assert_eq!(row_title(&session), "New session");
        session.url = "https://www.example.com/a".into();
        assert_eq!(row_title(&session), "example.com");
        session.title = "  Example Domain ".into();
        assert_eq!(row_title(&session), "Example Domain");
    }

    #[test]
    fn every_state_has_a_plain_word() {
        for (state, word) in [
            (SessionState::Connecting, "Connecting"),
            (SessionState::Loading, "Loading"),
            (SessionState::Ready, "Ready"),
            (SessionState::Closed, "Ended"),
            (SessionState::Failed("x".into()), "Failed"),
        ] {
            assert_eq!(state_word(&state), word);
        }
    }

    #[test]
    fn credits_are_short_and_grouped() {
        assert_eq!(credits(0.), "0");
        assert_eq!(credits(12.), "12");
        assert_eq!(credits(12.5), "12.5");
        assert_eq!(credits(0.126), "0.13");
        assert_eq!(credits(1234567.891), "1,234,567.89");
        assert_eq!(credits(1000.), "1,000");
        assert_eq!(credits(-1500.25), "-1,500.25");
        assert_eq!(credits(f64::NAN), "0");
    }

    #[test]
    fn credits_left_come_from_the_selected_session_first() {
        let mut a = fake(1, SessionState::Ready);
        let mut b = fake(2, SessionState::Ready);
        assert_eq!(credits_left(&[a.clone(), b.clone()], Some(0)), None);
        b.credits_left = Some(40.);
        assert_eq!(credits_left(&[a.clone(), b.clone()], Some(0)), Some(40.));
        a.credits_left = Some(41.);
        assert_eq!(credits_left(&[a.clone(), b.clone()], Some(0)), Some(41.));
        assert_eq!(credits_left(&[a, b], None), Some(40.));
    }

    #[test]
    fn only_a_refused_key_counts_as_an_auth_failure() {
        assert!(is_auth_failure(&SessionState::Failed(
            OrbError::Auth.to_string()
        )));
        assert!(!is_auth_failure(&SessionState::Failed(
            OrbError::Timeout.to_string()
        )));
        assert!(!is_auth_failure(&SessionState::Ready));
    }

    #[test]
    fn log_times_count_from_the_session_s_start() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        assert_eq!(log_time(start, start), "0:00");
        assert_eq!(log_time(start, start + Duration::from_secs(75)), "1:15");
        // A clock that went backwards shows as the start.
        assert_eq!(log_time(start, SystemTime::UNIX_EPOCH), "0:00");
    }

    #[test]
    fn a_long_text_is_cut_at_a_character() {
        assert_eq!(preview("short", 10), "short");
        let cut = preview("ab\u{e9}cdef", 3);
        assert!(cut.starts_with("ab\n\n"), "{cut}");
        assert!(cut.contains("5 more characters"), "{cut}");
    }
}
