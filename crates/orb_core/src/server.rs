//! Pointing the app at a stand-in for the browser service, for tests.
//!
//! The key goes to whatever address is used here, so two rules keep it safe. The
//! address must be on this computer, and the stored key is never sent to it: a
//! program that can set a variable for the app must not be able to read the keychain
//! through it. Only a key that came from the environment itself is used.

use crate::key::{self, Source};

/// The environment variable that names the stand-in, such as `ws://127.0.0.1:9000`.
pub const ENV: &str = "SPIDER_ORB_SERVER";

/// The stand-in to use with a key from `source`, or `None` for the public service.
/// A value that is turned down is reported on stderr.
pub fn from_env(source: Option<Source>) -> Option<String> {
    let value = std::env::var(ENV).ok()?;
    if value.trim().is_empty() {
        return None;
    }
    match accept(&value, source) {
        Ok(server) => Some(server),
        Err(why) => {
            eprintln!("{ENV} is ignored: {why}");
            None
        }
    }
}

fn accept(value: &str, source: Option<Source>) -> Result<String, String> {
    let server = local(value)
        .ok_or("it must be an address on this computer, such as ws://127.0.0.1:9000")?;
    if source != Some(Source::Environment) {
        return Err(format!("it needs a key in {}", key::ENV));
    }
    Ok(server)
}

/// The address, when it is a plain WebSocket address on this computer with a port.
fn local(value: &str) -> Option<String> {
    let url = url::Url::parse(value.trim()).ok()?;
    let here = match url.host()? {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
    };
    let plain = url.scheme() == "ws"
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    // Rebuilt from the parsed parts, so what is dialed is what was checked.
    (here && plain).then(|| Some(format!("ws://{}:{}", url.host_str()?, url.port()?)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_on_this_computer_is_accepted() {
        for (value, server) in [
            (" ws://127.0.0.1:9000 ", "ws://127.0.0.1:9000"),
            ("ws://localhost:9000/", "ws://localhost:9000"),
            ("ws://[::1]:9000", "ws://[::1]:9000"),
        ] {
            assert_eq!(local(value).as_deref(), Some(server), "{value}");
        }
    }

    #[test]
    fn any_other_address_is_refused() {
        for value in [
            "",
            "127.0.0.1:9000",
            "ws://127.0.0.1",
            "wss://127.0.0.1:9000",
            "http://127.0.0.1:9000",
            "ws://example.com:9000",
            "ws://127.0.0.1.example.com:9000",
            "ws://localhost.example.com:9000",
            "ws://127.0.0.1@example.com:9000",
            "ws://127.0.0.1:9000@example.com:80",
            "ws://user@127.0.0.1:9000",
            "ws://0.0.0.0:9000",
            "ws://127.0.0.1:9000/path",
            "ws://127.0.0.1:9000/?a=b",
        ] {
            assert_eq!(local(value), None, "{value}");
        }
    }

    #[test]
    fn the_stored_key_never_goes_to_a_stand_in() {
        let server = "ws://127.0.0.1:9000";
        assert!(accept(server, Some(Source::Environment)).is_ok());
        assert!(accept(server, Some(Source::Keychain)).is_err());
        assert!(accept(server, None).is_err());
    }
}
