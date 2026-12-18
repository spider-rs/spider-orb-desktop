//! Turning the SDK's errors into ones fit to show a person, with the key removed.

use spider_browser::SpiderError;

use crate::OrbError;

/// Remove the key from text before it is shown or stored.
///
/// The SDK puts the key in the address it connects to, as `token=`. An error that
/// quotes that address would carry the key into a log line, so every piece of text
/// that comes back from the SDK or the network passes through here.
pub(crate) fn scrub(text: &str, key: &str) -> String {
    let mut clean = text.to_string();
    if !key.is_empty() {
        clean = clean.replace(key, "***");
        let encoded: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
        if encoded != key {
            clean = clean.replace(&encoded, "***");
        }
    }
    // A key that was cut short or re-encoded would slip past the exact match above,
    // so the value of any `token=` goes too.
    let mut out = String::with_capacity(clean.len());
    let mut rest = clean.as_str();
    while let Some(at) = rest.find("token=") {
        let after = at + "token=".len();
        out.push_str(&rest[..after]);
        out.push_str("***");
        let value = &rest[after..];
        let end = value
            .find(|c: char| c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ')' | '>' | '#'))
            .unwrap_or(value.len());
        rest = &value[end..];
    }
    out.push_str(rest);
    out
}

/// The SDK's own labels mean nothing to a person, so they come off the front.
fn tidy(message: &str, key: &str) -> String {
    let mut text = message.trim();
    for label in [
        "WebSocket error: ",
        "CDP error: ",
        "BiDi error: ",
        "Navigation failed: ",
        "IO error: ",
    ] {
        text = text.strip_prefix(label).unwrap_or(text);
    }
    scrub(text, key)
}

/// The status of a refused upgrade, read from text like `HTTP error: 401 Unauthorized`.
fn http_status(message: &str) -> Option<u16> {
    let rest = &message[message.find("HTTP error: ")? + "HTTP error: ".len()..];
    rest.get(..3)?.parse().ok()
}

/// What a close code from the service means. The codes are the ones the SDK reads.
pub(crate) fn from_close(code: u16, reason: &str, key: &str) -> OrbError {
    match code {
        4001 => OrbError::Auth,
        4002 => OrbError::OutOfCredits,
        _ if reason.trim().is_empty() => OrbError::Connection("the connection closed".into()),
        _ => OrbError::Connection(format!(
            "the connection closed ({})",
            scrub(reason.trim(), key)
        )),
    }
}

pub(crate) fn from_sdk(error: SpiderError, key: &str) -> OrbError {
    match error {
        SpiderError::Auth(_) => OrbError::Auth,
        SpiderError::RateLimit { .. } => OrbError::RateLimit,
        SpiderError::Connection { message, ws_code } => {
            if let Some(code @ (4001 | 4002)) = ws_code {
                return from_close(code, "", key);
            }
            // The SDK reports a refused upgrade as a plain connection error, so the
            // status has to be read out of its text.
            match http_status(&message) {
                Some(401 | 403) => OrbError::Auth,
                Some(402) => OrbError::OutOfCredits,
                Some(429) => OrbError::RateLimit,
                _ => OrbError::Connection(tidy(&message, key)),
            }
        }
        SpiderError::BackendUnavailable(message) => OrbError::Connection(tidy(&message, key)),
        SpiderError::Blocked(message) | SpiderError::Navigation(message) => {
            OrbError::Navigation(tidy(&message, key))
        }
        SpiderError::Timeout(_) => OrbError::Timeout,
        // A load the SDK sees no point in retrying comes back as a protocol error.
        SpiderError::Protocol(message) if message.starts_with("Navigation failed: ") => {
            OrbError::Navigation(tidy(&message, key))
        }
        SpiderError::Protocol(message)
        | SpiderError::Llm(message)
        | SpiderError::Other(message) => OrbError::Other(tidy(&message, key)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-secret-123";

    #[test]
    fn the_key_never_survives_a_scrub() {
        let text = format!("failed ws://host/v1/browser?token={KEY}&mode=cua then {KEY} again");
        let clean = scrub(&text, KEY);
        assert!(!clean.contains(KEY));
        assert_eq!(
            clean,
            "failed ws://host/v1/browser?token=***&mode=cua then *** again"
        );
    }

    #[test]
    fn a_token_value_goes_even_when_it_is_not_the_key() {
        assert_eq!(scrub("x?token=abc def", KEY), "x?token=*** def");
        assert_eq!(scrub("token=abc", ""), "token=***");
        assert_eq!(scrub("no secrets here", KEY), "no secrets here");
    }

    #[test]
    fn an_encoded_key_goes_too() {
        let key = "a b&c";
        assert_eq!(scrub("see a+b%26c here", key), "see *** here");
    }

    #[test]
    fn refused_upgrades_map_by_status() {
        let refused = |status: &str| {
            from_sdk(
                SpiderError::connection(format!("WebSocket error: HTTP error: {status}")),
                KEY,
            )
        };
        assert_eq!(refused("401 Unauthorized"), OrbError::Auth);
        assert_eq!(refused("403 Forbidden"), OrbError::Auth);
        assert_eq!(refused("402 Payment Required"), OrbError::OutOfCredits);
        assert_eq!(refused("429 Too Many Requests"), OrbError::RateLimit);
        assert_eq!(
            refused("500 Internal Server Error"),
            OrbError::Connection("HTTP error: 500 Internal Server Error".into())
        );
    }

    #[test]
    fn close_codes_map() {
        assert_eq!(from_close(4001, "bad", KEY), OrbError::Auth);
        assert_eq!(from_close(4002, "", KEY), OrbError::OutOfCredits);
        assert_eq!(
            from_close(1006, "", KEY),
            OrbError::Connection("the connection closed".into())
        );
        assert_eq!(
            from_sdk(SpiderError::connection_with_code("x", 4001), KEY),
            OrbError::Auth
        );
    }

    #[test]
    fn sdk_errors_lose_their_labels_and_the_key() {
        assert_eq!(
            from_sdk(
                SpiderError::Protocol("Navigation failed: net::ERR_NAME_NOT_RESOLVED".into()),
                KEY
            ),
            OrbError::Navigation("net::ERR_NAME_NOT_RESOLVED".into())
        );
        assert_eq!(
            from_sdk(SpiderError::Timeout("CDP command timeout".into()), KEY),
            OrbError::Timeout
        );
        let leaked = from_sdk(
            SpiderError::connection(format!("WebSocket error: bad url ?token={KEY}")),
            KEY,
        );
        assert!(!leaked.to_string().contains(KEY));
        assert!(!format!("{leaked:?}").contains(KEY));
    }
}
