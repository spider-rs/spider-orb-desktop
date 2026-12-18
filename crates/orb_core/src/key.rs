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

/// Where a key came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Environment,
    Keychain,
}

/// The key to use, and where it came from. `None` when the person has not given one.
pub fn load() -> Option<(String, Source)> {
    todo!()
}

/// Tidy what a person pasted: trim it, and drop a leading `Bearer `. `None` when
/// nothing usable is left.
pub fn clean(_pasted: &str) -> Option<String> {
    todo!()
}

/// Store the key in the keychain, replacing any that is there.
pub fn save(_key: &str) -> Result<(), OrbError> {
    todo!()
}

/// Remove the stored key. Not an error when there is none.
pub fn clear() -> Result<(), OrbError> {
    todo!()
}
