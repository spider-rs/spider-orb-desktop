//! Reading the feed and downloading an update.

use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::feed::{FEED_CAP, Release};

/// Make the client every request goes through. It follows redirects to https only,
/// since a release file is served from another host than the page that names it.
pub(crate) fn client(timeout: Duration, local_http: bool) -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        let secure = attempt.url().scheme() == "https";
        if attempt.previous().len() >= 5 || !(secure || local_http) {
            attempt.error("an update may only be fetched over https")
        } else {
            attempt.follow()
        }
    });
    reqwest::Client::builder()
        .user_agent(concat!("spider-orb/", env!("CARGO_PKG_VERSION")))
        .redirect(policy)
        .connect_timeout(timeout)
        .read_timeout(timeout)
        .build()
        .map_err(|error| format!("Could not set up the connection: {error}"))
}

/// The feed's text.
pub(crate) async fn feed(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let failed = |error: reqwest::Error| {
        let error = error.without_url();
        format!("Could not reach the update feed: {error}")
    };
    let mut response = client.get(url).send().await.map_err(failed)?;
    if !response.status().is_success() {
        return Err(format!(
            "The update feed answered {}.",
            response.status().as_u16()
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        body.extend_from_slice(&chunk);
        if body.len() > FEED_CAP {
            return Err("The update feed is too large.".into());
        }
    }
    String::from_utf8(body).map_err(|_| "The update feed is not text.".into())
}

/// Download `release` to `to`, which must not exist yet. `progress` hears the bytes
/// so far. The file is whole and matches the feed's size and checksum, or it is gone.
pub(crate) async fn download(
    client: &reqwest::Client,
    release: &Release,
    to: &Path,
    progress: impl Fn(u64),
) -> Result<(), String> {
    let result = save(client, release, to, progress).await;
    if result.is_err() {
        let _ = std::fs::remove_file(to);
    }
    result
}

async fn save(
    client: &reqwest::Client,
    release: &Release,
    to: &Path,
    progress: impl Fn(u64),
) -> Result<(), String> {
    let failed = |error: reqwest::Error| {
        let error = error.without_url();
        format!("The download stopped: {error}")
    };
    let mut response = client.get(&release.url).send().await.map_err(failed)?;
    if !response.status().is_success() {
        return Err(format!(
            "The download answered {}.",
            response.status().as_u16()
        ));
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|error| format!("Could not save the download: {error}"))?;
    let mut hash = Sha256::new();
    let mut got = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        got += chunk.len() as u64;
        if got > release.size {
            return Err("The download is larger than the feed said.".into());
        }
        hash.update(&chunk);
        file.write_all(&chunk)
            .map_err(|error| format!("Could not save the download: {error}"))?;
        progress(got);
    }
    if got != release.size {
        return Err("The download ended early.".into());
    }
    file.sync_all()
        .map_err(|error| format!("Could not save the download: {error}"))?;
    if hex(&hash.finalize()) != release.sha256 {
        return Err("The download does not match its checksum.".into());
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
