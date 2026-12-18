//! Remote browser sessions, with no window code.
//!
//! This is the only crate that names `spider-browser`. The window (`orb_app`) and the
//! local HTTP API (`orb_api`) both work through [`Sessions`], so one set of tests
//! against `orb_fixture` covers what either of them can do.
//!
//! `Sessions` owns a tokio runtime on its own thread. Every method here returns at
//! once, and the futures it hands back can be awaited on any executor, so a caller
//! needs no tokio of its own.

mod actor;
mod entry;
mod errors;
mod events;
pub mod key;
mod line;
mod link;
pub mod links;
pub mod server;
mod sessions;

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

pub use sessions::{Sessions, Updates};

/// Names one session for as long as the app runs. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// How [`Sessions`] reaches the service.
#[derive(Clone)]
pub struct Config {
    /// The person's Spider API key.
    pub api_key: String,
    /// The WebSocket address of the browser service. `None` is the public service.
    /// Tests point this at `orb_fixture`.
    pub server_url: Option<String>,
    /// The pause between two live pictures of a page.
    pub frame_interval: Duration,
    /// How many sessions may be open at once. Opening one more fails.
    pub max_sessions: usize,
}

// Written by hand so that printing a `Config` can never show the key.
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("api_key", &"***")
            .field("server_url", &self.server_url)
            .field("frame_interval", &self.frame_interval)
            .field("max_sessions", &self.max_sessions)
            .finish()
    }
}

impl Config {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            server_url: None,
            frame_interval: Duration::from_millis(400),
            max_sessions: 8,
        }
    }
}

/// Which browser the service runs for a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Browser {
    /// The service picks.
    #[default]
    Auto,
    Chrome,
}

impl Browser {
    /// The name the service knows this browser by.
    pub fn as_str(self) -> &'static str {
        match self {
            Browser::Auto => "auto",
            Browser::Chrome => "chrome",
        }
    }
}

/// What the service does when a page shows a CAPTCHA.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Captcha {
    Off,
    Detect,
    #[default]
    Solve,
}

impl Captcha {
    pub const ALL: [Captcha; 3] = [Captcha::Off, Captcha::Detect, Captcha::Solve];

    pub fn as_str(self) -> &'static str {
        match self {
            Captcha::Off => "off",
            Captcha::Detect => "detect",
            Captcha::Solve => "solve",
        }
    }
}

/// What a person chooses when they open a session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionOptions {
    /// The first page to load. `None` opens a blank page.
    pub url: Option<String>,
    pub browser: Browser,
    /// 0 lets the service raise stealth as it needs to. 1 to 3 pin a level.
    pub stealth: u8,
    /// A two-letter country code for the exit address, such as `US`.
    pub country: Option<String>,
    pub captcha: Captcha,
    /// Ask the service to record the session.
    pub record: bool,
    /// The remote page's size in CSS pixels.
    pub viewport: (u32, u32),
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            url: None,
            browser: Browser::Auto,
            stealth: 0,
            country: None,
            captcha: Captcha::Solve,
            record: false,
            viewport: (1280, 800),
        }
    }
}

/// Where a session is in its life.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "reason", rename_all = "lowercase")]
pub enum SessionState {
    /// The socket is not up yet.
    Connecting,
    /// Connected, and no page load is running.
    Ready,
    /// A page load is running.
    Loading,
    /// Ended by the person or the app.
    Closed,
    /// Ended by an error. The text is fit to show a person.
    Failed(String),
}

impl SessionState {
    /// True while the session can still take commands.
    pub fn is_open(&self) -> bool {
        matches!(self, SessionState::Ready | SessionState::Loading)
    }
}

/// One session as it stands now. Cheap to clone; the window reads one per repaint.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionSnapshot {
    pub id: SessionId,
    #[serde(flatten)]
    pub state: SessionState,
    /// The page's address, empty before the first load.
    pub url: String,
    pub title: String,
    /// The browser the service gave the session, which can differ from the one asked
    /// for when `Browser::Auto` was chosen or the service switched after a failure.
    pub browser: String,
    /// The stealth level in force now.
    pub stealth_level: u8,
    /// Credits this session has used, once the service has said.
    pub credits_used: Option<f64>,
    /// Credits left on the account, as last reported.
    pub credits_left: Option<f64>,
    pub options: SessionOptions,
    /// Written out as seconds since 1970.
    #[serde(serialize_with = "unix_seconds")]
    pub opened_at: SystemTime,
    /// Whether live pictures are being taken.
    pub live: bool,
    /// True while the page does not answer. It clears by itself when the page does.
    pub busy: bool,
    /// The number of the newest picture, 0 when there is none yet.
    pub frame_seq: u64,
}

/// What a line in a session's log is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Info,
    Navigation,
    Captcha,
    Stealth,
    Retry,
    Metering,
    Recording,
    Error,
}

/// One line in a session's log.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogEntry {
    #[serde(serialize_with = "unix_seconds")]
    pub at: SystemTime,
    pub kind: LogKind,
    pub text: String,
}

/// How a picture's bytes are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameFormat {
    Jpeg,
    Png,
}

/// One live picture of the remote page.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Rises by one with each picture of a session.
    pub seq: u64,
    pub format: FrameFormat,
    pub bytes: Arc<[u8]>,
    /// The remote page's size in CSS pixels when the picture was taken. A click at
    /// the picture's centre is a click at (`width` / 2, `height` / 2).
    pub width: u32,
    pub height: u32,
}

/// Something to do in a session. Sent with [`Sessions::send`], which does not wait.
/// A command that fails writes an `Error` line to the session's log.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Load an address. One without a scheme gets `https://`.
    Navigate(String),
    Back,
    Forward,
    Reload,
    /// Give up on the load that is running. It goes ahead of everything queued.
    Stop,
    /// Positions are in the remote page's CSS pixels.
    Click {
        x: f64,
        y: f64,
    },
    /// The second click of a double click. The first is sent as a `Click`.
    DoubleClick {
        x: f64,
        y: f64,
    },
    Hover {
        x: f64,
        y: f64,
    },
    /// Type text into whatever has focus.
    Type(String),
    /// Press one key by its DOM name: `Enter`, `Tab`, `Backspace`, `ArrowDown`.
    Key(String),
    /// Scroll the page by this many CSS pixels.
    Scroll {
        dx: f64,
        dy: f64,
    },
    Resize {
        width: u32,
        height: u32,
    },
    /// Start or stop live pictures. The window stops them when it is hidden.
    SetLive(bool),
    Close,
}

/// Something to read from a session. Sent with [`Sessions::request`].
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// The page's HTML as rendered now.
    Html,
    /// A PNG of the page.
    Screenshot,
    /// Structured data the service reads off the page, with no selectors given.
    Scrape,
    /// The page as a program needs it: its text, and what is in view to click or type
    /// into, with positions. Waits for a load that is still running.
    Look,
    /// A JPEG of the part of the page in view. Its pixels are the positions that
    /// [`Command::Click`] takes.
    View,
}

/// The answer to a [`Request`].
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Html(String),
    Screenshot(Vec<u8>),
    Scrape(serde_json::Value),
    Look(serde_json::Value),
    View(Vec<u8>),
}

/// What changed. The window repaints on these; it reads the new state from
/// [`Sessions`] and never from the update itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    Opened(SessionId),
    /// State, address, title, browser, stealth or credits changed.
    Changed(SessionId),
    /// A new picture is ready.
    Frame(SessionId),
    /// A line was added to the log.
    Log(SessionId),
    /// The session ended. Its snapshot and log stay readable until it is removed.
    Ended(SessionId),
    Removed(SessionId),
}

/// Why something did not work. Every message is fit to show a person as it is.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OrbError {
    #[error("Spider did not accept this API key. Check it at spider.cloud and paste it again.")]
    Auth,
    #[error("Spider is limiting requests for this key. Wait a moment and try again.")]
    RateLimit,
    #[error("This account is out of credits. Add credits at spider.cloud to go on.")]
    OutOfCredits,
    #[error("Could not reach Spider: {0}")]
    Connection(String),
    #[error("The page did not load: {0}")]
    Navigation(String),
    #[error("The browser took too long to answer.")]
    Timeout,
    #[error("There is no session {0}.")]
    NoSession(SessionId),
    #[error("This session has ended.")]
    Ended,
    #[error("{0} sessions are open, which is the most allowed. Close one first.")]
    TooMany(usize),
    #[error("{0}")]
    Other(String),
}

fn unix_seconds<S: serde::Serializer>(time: &SystemTime, to: S) -> Result<S::Ok, S::Error> {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    to.serialize_u64(seconds)
}
