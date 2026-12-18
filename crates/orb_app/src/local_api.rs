//! The local HTTP API, as the window sees it.
//!
//! Beside `main`, which serves agents with no window, this is the only file that names
//! `orb_api`, and [`start`] holds the only call into it. The rest of the window works with [`Running`] and the two
//! functions that write the examples.

use std::any::Any;
use std::net::SocketAddr;

use orb_core::{Sessions, key};

/// The port the local API asks for. It is only ever opened on 127.0.0.1.
pub const PORT: u16 = 7717;

/// A local API that is listening. Dropping it stops the listener.
pub struct Running {
    pub addr: SocketAddr,
    /// The bearer token a caller must send. Made fresh each time the API starts.
    pub token: String,
    /// Whatever `orb_api` hands back to keep the listener alive.
    _server: Box<dyn Any>,
}

/// Whether this run tells `spider-orb mcp` where the window is. Tests and pictures for
/// design review leave the person's keychain alone.
const SHARED: bool = !cfg!(any(test, feature = "shots"));

impl Drop for Running {
    fn drop(&mut self) {
        if SHARED {
            key::forget_window();
        }
    }
}

impl Running {
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

/// Start the local API on this computer only. `orb_api::serve` takes a port and
/// never an address, so the listener cannot be opened to the network.
pub fn start(sessions: Sessions, port: u16) -> Result<Running, String> {
    let server = orb_api::serve(sessions, port).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AddrInUse {
            format!("Port {port} is in use by another program.")
        } else {
            format!("Could not start the local API: {error}")
        }
    })?;
    let window = key::Window {
        port: server.port(),
        token: server.token().to_owned(),
        proof: server.proof().to_owned(),
    };
    if SHARED && let Err(error) = key::share_window(&window) {
        // The API works all the same. An agent then runs its sessions on its own.
        eprintln!("Could not tell agents about this window: {error}");
    }
    Ok(Running {
        addr: server.addr(),
        token: server.token().to_owned(),
        _server: Box::new(server),
    })
}

/// The command that gives Claude Code this app's browser.
pub fn agent_setup() -> String {
    // An AppImage runs from a folder that is gone once it quits, so it names its file.
    let program = std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .map_or_else(
            || "spider-orb".to_string(),
            |path| path.display().to_string(),
        );
    format!("claude mcp add spider-orb -- \"{program}\" mcp")
}

/// A curl call that lists the open sessions.
pub fn curl_list(base_url: &str) -> String {
    format!("curl {base_url}/v1/sessions \\\n  -H \"Authorization: Bearer $SPIDER_ORB_TOKEN\"")
}

/// A curl call that opens a session on a page.
pub fn curl_open(base_url: &str) -> String {
    format!(
        "curl -X POST {base_url}/v1/sessions \\\n  \
         -H \"Authorization: Bearer $SPIDER_ORB_TOKEN\" \\\n  \
         -H \"Content-Type: application/json\" \\\n  \
         -d '{{\"url\": \"https://example.com\"}}'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_examples_name_the_token_and_never_hold_one() {
        let base = "http://127.0.0.1:7717";
        for example in [curl_list(base), curl_open(base)] {
            assert!(example.contains("$SPIDER_ORB_TOKEN"));
            assert!(example.contains(" http://127.0.0.1:7717/v1/sessions \\\n"));
        }
        assert!(curl_open(base).ends_with("-d '{\"url\": \"https://example.com\"}'"));
    }
}
