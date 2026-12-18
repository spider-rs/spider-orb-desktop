//! Where the person's Spider API key is kept.
//!
//! The key lives in the system keychain and nowhere else. It is never written to a
//! file, a log line or an error message.

use crate::OrbError;

/// The environment variable that carries a key. It wins over the keychain, so a
/// person can try another key for one run without changing what is stored.
pub const ENV: &str = "SPIDER_API_KEY";

/// The keychain entry's service and account names.
pub const SERVICE: &str = "cloud.spider.orb";
pub const ACCOUNT: &str = "api-key";
/// The entry that tells `spider-orb mcp` how to reach the open window.
const WINDOW: &str = "local-api";

/// Where a key came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Environment,
    Keychain,
}

/// The key to use, and where it came from. `None` when the person has not given one.
pub fn load() -> Option<(String, Source)> {
    load_from(std::env::var(ENV).ok(), &Keychain(ACCOUNT))
}

/// Tidy what a person pasted: trim it, and drop a leading `Bearer `. `None` when
/// nothing usable is left.
pub fn clean(pasted: &str) -> Option<String> {
    let mut key = pasted.trim();
    // Keys are often copied out of a header or a quoted example.
    for quote in ['"', '\'', '`'] {
        if let Some(inner) = key
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            key = inner.trim();
        }
    }
    if let Some(prefix) = key.get(..7)
        && prefix.eq_ignore_ascii_case("bearer ")
    {
        key = key[7..].trim();
    }
    // A key is one word. Anything with a gap or a control character in it is a
    // sentence or a broken paste, and sending it would only fail later.
    if key.is_empty()
        || key.eq_ignore_ascii_case("bearer")
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(key.to_string())
}

/// Store the key in the keychain, replacing any that is there.
pub fn save(key: &str) -> Result<(), OrbError> {
    save_to(&Keychain(ACCOUNT), key)
}

/// Remove the stored key. Not an error when there is none.
pub fn clear() -> Result<(), OrbError> {
    clear_from(&Keychain(ACCOUNT))
}

/// Leave word of the window's local API, its port and token, for the same program when
/// an agent starts it. The keychain keeps the token out of every file.
pub fn share_window(port: u16, token: &str) -> Result<(), OrbError> {
    Keychain(WINDOW)
        .set(&format!("{port} {token}"))
        .map_err(OrbError::Other)
}

/// The port and token of the window's local API, if a window left word of one. It may
/// have stopped since.
pub fn window() -> Option<(u16, String)> {
    window_from(&Keychain(WINDOW).get().ok().flatten()?)
}

/// Take back what [`share_window`] left.
pub fn forget_window() {
    let _ = Keychain(WINDOW).delete();
}

fn window_from(stored: &str) -> Option<(u16, String)> {
    let (port, token) = stored.split_once(' ')?;
    Some((port.parse().ok()?, token.to_string()))
}

/// A place a key can be kept. The real one is the system keychain; tests use one in
/// memory so that they never touch a person's stored key.
trait Store {
    /// The stored key, or `None` when there is none.
    fn get(&self) -> Result<Option<String>, String>;
    fn set(&self, key: &str) -> Result<(), String>;
    /// Removing a key that is not there succeeds.
    fn delete(&self) -> Result<(), String>;
}

/// Keychain Services on macOS, the Credential Manager on Windows and the Secret
/// Service on Linux, as `keyring` picks them. It holds the entry's account name.
struct Keychain(&'static str);

impl Keychain {
    fn entry(&self) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, self.0).map_err(|error| error.to_string())
    }
}

impl Store for Keychain {
    fn get(&self) -> Result<Option<String>, String> {
        match self.entry()?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn set(&self, key: &str) -> Result<(), String> {
        self.entry()?
            .set_password(key)
            .map_err(|error| error.to_string())
    }

    fn delete(&self) -> Result<(), String> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

fn load_from(environment: Option<String>, store: &dyn Store) -> Option<(String, Source)> {
    if let Some(key) = environment.as_deref().and_then(clean) {
        return Some((key, Source::Environment));
    }
    // A keychain that cannot be read is the same to the person as an empty one:
    // the app asks for the key.
    let stored = store.get().ok().flatten()?;
    clean(&stored).map(|key| (key, Source::Keychain))
}

fn save_to(store: &dyn Store, key: &str) -> Result<(), OrbError> {
    let key = clean(key).ok_or_else(|| {
        OrbError::Other("That does not look like an API key. Paste the key on its own.".into())
    })?;
    store.set(&key).map_err(|error| {
        OrbError::Other(format!(
            "Could not save the key to the system keychain: {error}"
        ))
    })
}

fn clear_from(store: &dyn Store) -> Result<(), OrbError> {
    store.delete().map_err(|error| {
        OrbError::Other(format!(
            "Could not remove the key from the system keychain: {error}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use arc_swap::ArcSwapOption;
    use std::sync::Arc;

    #[derive(Default)]
    struct Memory {
        key: ArcSwapOption<String>,
        broken: bool,
    }

    impl Store for Memory {
        fn get(&self) -> Result<Option<String>, String> {
            if self.broken {
                return Err("the keychain is locked".into());
            }
            Ok(self.key.load_full().map(|key| String::clone(&key)))
        }

        fn set(&self, key: &str) -> Result<(), String> {
            if self.broken {
                return Err("the keychain is locked".into());
            }
            self.key.store(Some(Arc::new(key.to_string())));
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            if self.broken {
                return Err("the keychain is locked".into());
            }
            self.key.store(None);
            Ok(())
        }
    }

    #[test]
    fn clean_tidies_a_paste() {
        assert_eq!(clean("  sk-abc  ").as_deref(), Some("sk-abc"));
        assert_eq!(clean("Bearer sk-abc").as_deref(), Some("sk-abc"));
        assert_eq!(clean("bearer   sk-abc\n").as_deref(), Some("sk-abc"));
        assert_eq!(clean("\"sk-abc\"").as_deref(), Some("sk-abc"));
        assert_eq!(clean(""), None);
        assert_eq!(clean("   "), None);
        assert_eq!(clean("Bearer "), None);
        assert_eq!(clean("my key is sk-abc"), None);
        // Quotes with nothing between them, nested and alone.
        for broken in ["\"'\"", "\"`\"", "'`'", "\"\"", "''"] {
            clean(broken);
        }
        assert_eq!(clean("\"\""), None);
        assert_eq!(clean("\"'abc'\"").as_deref(), Some("abc"));
    }

    #[test]
    fn the_environment_wins_over_the_keychain() {
        let store = Memory::default();
        save_to(&store, "sk-stored").unwrap();
        assert_eq!(
            load_from(Some("sk-env".into()), &store),
            Some(("sk-env".into(), Source::Environment))
        );
        assert_eq!(
            load_from(None, &store),
            Some(("sk-stored".into(), Source::Keychain))
        );
        // An empty variable is the same as none.
        assert_eq!(
            load_from(Some("  ".into()), &store),
            Some(("sk-stored".into(), Source::Keychain))
        );
    }

    #[test]
    fn a_window_is_a_port_and_a_token() {
        assert_eq!(window_from("7717 abc"), Some((7717, "abc".into())));
        for broken in ["", "7717", "x abc", "99999 abc"] {
            assert_eq!(window_from(broken), None, "{broken}");
        }
    }

    #[test]
    fn nothing_stored_is_no_key() {
        assert_eq!(load_from(None, &Memory::default()), None);
    }

    #[test]
    fn save_replaces_and_clear_removes() {
        let store = Memory::default();
        save_to(&store, " Bearer sk-one ").unwrap();
        assert_eq!(store.get().unwrap().as_deref(), Some("sk-one"));
        save_to(&store, "sk-two").unwrap();
        assert_eq!(store.get().unwrap().as_deref(), Some("sk-two"));
        clear_from(&store).unwrap();
        assert_eq!(load_from(None, &store), None);
        // Clearing again is not an error.
        clear_from(&store).unwrap();
    }

    #[test]
    fn an_unusable_key_is_not_saved() {
        let store = Memory::default();
        assert!(save_to(&store, "   ").is_err());
        assert_eq!(store.get().unwrap(), None);
    }

    #[test]
    fn a_broken_keychain_fails_without_showing_the_key() {
        let store = Memory {
            broken: true,
            ..Memory::default()
        };
        let error = save_to(&store, "sk-secret").unwrap_err();
        assert!(!error.to_string().contains("sk-secret"));
        assert!(clear_from(&store).is_err());
        assert_eq!(load_from(None, &store), None);
    }
}
