//! What a person types in the address field, and how an address is shown in a list.

/// Turn typed text into an address to load. `None` when it cannot be one: nothing
/// typed, a space inside it, or a scheme a remote page should not be sent to.
pub fn tidy(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = typed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        // A scheme with nothing after it is not an address yet.
        return (!typed.split_once("://")?.1.is_empty()).then(|| typed.to_owned());
    }
    if lower == "about:blank" {
        return Some(lower);
    }
    if lower.contains("://")
        || ["javascript:", "data:", "file:", "about:"]
            .iter()
            .any(|s| lower.starts_with(s))
    {
        return None;
    }
    Some(format!("https://{}", typed.trim_start_matches('/')))
}

/// The host of an address, without `www.`, for a row that has no page title yet.
/// An address that has no host comes back whole.
pub fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() { address } else { host }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_host_gets_https() {
        assert_eq!(tidy("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(
            tidy("  example.com/a?b=1  ").as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            tidy("example.com:8080").as_deref(),
            Some("https://example.com:8080")
        );
        assert_eq!(
            tidy("//example.com").as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn a_full_address_is_kept_as_typed() {
        assert_eq!(
            tidy("http://example.com/Path").as_deref(),
            Some("http://example.com/Path")
        );
        assert_eq!(
            tidy("HTTPS://Example.com").as_deref(),
            Some("HTTPS://Example.com")
        );
        assert_eq!(tidy("about:blank").as_deref(), Some("about:blank"));
    }

    #[test]
    fn text_that_is_no_address_is_refused() {
        for typed in [
            "",
            "   ",
            "two words",
            "https://",
            "javascript:alert(1)",
            "file:///etc/hosts",
            "data:text/html,hi",
            "ftp://example.com",
            "about:config",
        ] {
            assert_eq!(tidy(typed), None, "{typed:?}");
        }
    }

    #[test]
    fn the_host_is_read_from_an_address() {
        assert_eq!(host("https://www.example.com/a/b"), "example.com");
        assert_eq!(host("http://user@example.com:8080?q"), "example.com:8080");
        assert_eq!(host("example.com#top"), "example.com");
        assert_eq!(host("about:blank"), "about:blank");
        assert_eq!(host(""), "");
    }
}
