//! The update feed: `latest.json`, attached to each release. It names the newest
//! version and, for each system, the file to download, its size and its SHA-256.

use serde_json::Value;

/// Where every update comes from. A feed that points anywhere else is refused.
pub const DOWNLOADS: &str = "https://github.com/spider-rs/spider-orb-desktop/releases/download/";

/// This computer's entry in the feed.
pub const PLATFORM: &str = if cfg!(target_os = "windows") {
    "windows-x86_64"
} else if cfg!(target_os = "linux") {
    "linux-x86_64"
} else if cfg!(target_arch = "aarch64") {
    "darwin-aarch64"
} else {
    "darwin-x86_64"
};

/// The largest feed and the largest download the app accepts.
pub const FEED_CAP: usize = 64 * 1024;
pub const SIZE_CAP: u64 = 400 * 1024 * 1024;
const NOTES_SHOWN: usize = 600;

/// A version of three numbers, as in 0.2.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub [u64; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut numbers = [0; 3];
        let mut parts = text.split('.');
        for number in &mut numbers {
            let part = parts.next()?;
            let digits = !part.is_empty() && part.len() <= 9;
            if !digits || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *number = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Self(numbers))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// A newer release, with everything about it checked that can be checked before it is
/// downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub url: String,
    /// 64 lower-case hex digits.
    pub sha256: String,
    pub size: u64,
}

/// True for an address an update may come from: a file of this project's releases, or,
/// where a test allows it, plain http to this computer.
pub fn allowed(url: &str, local_http: bool) -> bool {
    let plain = !url.chars().any(|c| c.is_whitespace() || c.is_control());
    let ours = url
        .strip_prefix(DOWNLOADS)
        .is_some_and(|rest| !rest.is_empty() && !rest.contains(".."));
    let local = local_http
        && url
            .strip_prefix("http://127.0.0.1:")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    plain && (ours || local)
}

/// Read the feed. `Ok(None)` when it names nothing newer than `current`.
pub fn newer(body: &str, current: Version, local_http: bool) -> Result<Option<Release>, String> {
    let feed: Value =
        serde_json::from_str(body).map_err(|_| "The update feed could not be read.".to_owned())?;
    let text = |value: &Value, name: &str| value.get(name)?.as_str().map(str::to_owned);
    let version = text(&feed, "version")
        .as_deref()
        .and_then(Version::parse)
        .ok_or("The update feed names no version.")?;
    if version <= current {
        return Ok(None);
    }
    let file = feed
        .get("platforms")
        .and_then(|platforms| platforms.get(PLATFORM))
        .ok_or("The newest version has no download for this system yet.")?;
    let url = text(file, "url").unwrap_or_default();
    if !allowed(&url, local_http) {
        return Err("The update feed points somewhere other than this project's releases.".into());
    }
    let sha256 = text(file, "sha256")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The update feed gives no checksum for the download.".into());
    }
    let size = file.get("size").and_then(Value::as_u64).unwrap_or(0);
    if size == 0 || size > SIZE_CAP {
        return Err("The update feed gives no size for the download, or too large a one.".into());
    }
    let notes: String = text(&feed, "notes")
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(NOTES_SHOWN)
        .collect();
    Ok(Some(Release {
        version,
        notes: notes.trim().to_owned(),
        url,
        sha256,
        size,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    pub(crate) fn feed(change: impl FnOnce(&mut Value)) -> String {
        let mut feed = json!({
            "version": "0.3.0",
            "notes": "Faster pictures.",
            "platforms": {
                PLATFORM: {
                    "url": format!("{DOWNLOADS}v0.3.0/Spider-Orb-0.3.0-arm64.dmg"),
                    "sha256": "A".repeat(64),
                    "size": 12_345_678
                }
            }
        });
        change(&mut feed);
        feed.to_string()
    }

    #[test]
    fn versions_are_three_numbers_and_compare_as_numbers() {
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert_eq!(version("0.2.0").to_string(), "0.2.0");
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "v1.2.3",
            "1..3",
            " 1.2.3",
            "1.2.3-beta",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_newer_release_is_read() {
        let found = newer(&feed(|_| {}), version("0.2.0"), false)
            .unwrap()
            .unwrap();
        assert_eq!(found.version, version("0.3.0"));
        assert_eq!(found.notes, "Faster pictures.");
        assert_eq!(found.sha256, "a".repeat(64));
        assert_eq!(found.size, 12_345_678);
    }

    #[test]
    fn the_same_or_an_older_version_is_no_update() {
        for current in ["0.3.0", "0.3.1", "1.0.0"] {
            assert_eq!(newer(&feed(|_| {}), version(current), false), Ok(None));
        }
    }

    #[test]
    fn a_feed_that_cannot_be_checked_is_refused() {
        let file = |f: &mut Value, name: &str, value: Value| f["platforms"][PLATFORM][name] = value;
        let refused = [
            "not json".to_owned(),
            "{}".to_owned(),
            feed(|f| f["version"] = json!("newest")),
            feed(|f| f["platforms"] = json!({})),
            feed(|f| file(f, "url", json!("https://example.com/Spider-Orb.dmg"))),
            feed(|f| file(f, "url", json!(format!("{DOWNLOADS}../../evil/x.dmg")))),
            feed(|f| file(f, "url", json!(DOWNLOADS))),
            feed(|f| file(f, "url", json!("http://127.0.0.1:8080/x"))),
            feed(|f| file(f, "url", Value::Null)),
            feed(|f| file(f, "sha256", json!("abc"))),
            feed(|f| file(f, "sha256", json!("z".repeat(64)))),
            feed(|f| file(f, "size", json!(0))),
            feed(|f| file(f, "size", json!(SIZE_CAP + 1))),
            feed(|f| file(f, "size", json!("big"))),
        ];
        for body in refused {
            assert!(newer(&body, version("0.2.0"), false).is_err(), "{body}");
        }
    }

    #[test]
    fn plain_http_is_only_for_tests_on_this_computer() {
        assert!(!allowed("http://127.0.0.1:8080/x", false));
        assert!(allowed("http://127.0.0.1:8080/x", true));
        for bad in [
            "http://127.0.0.1.evil.test/x",
            "http://localhost:80/x",
            "https://github.com/x",
        ] {
            assert!(!allowed(bad, true), "{bad}");
        }
    }

    #[test]
    fn notes_are_kept_short_and_plain() {
        let long = format!("Line one\n\u{7}{}", "x".repeat(5_000));
        let found = newer(&feed(|f| f["notes"] = json!(long)), version("0.2.0"), false)
            .unwrap()
            .unwrap();
        assert_eq!(found.notes.chars().count(), NOTES_SHOWN);
        assert!(!found.notes.contains('\u{7}'));
    }
}
