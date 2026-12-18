//! Keeps Spider Orb up to date from this project's GitHub releases.
//!
//! Every few hours the app reads `latest.json` from the newest release. When it names a
//! newer version, the app downloads that version's file for this system, checks its
//! size and SHA-256 against the feed, and readies it beside the installed app. On a Mac
//! the new app must also carry Spider's Developer ID signature. The update goes in when
//! the app quits, or at once when the person asks. `docs/updates.md` lists each step
//! and what happens when it is cut short.

mod apply;
pub mod feed;
mod fetch;
mod place;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use arc_swap::{ArcSwap, ArcSwapOption};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

pub use apply::REQUIREMENT;
use apply::Staged;
pub use feed::{Release, Version};
pub use place::{Blocked, Place};

/// The feed of the newest release. A draft or a pre-release is never the newest.
pub const FEED: &str =
    "https://github.com/spider-rs/spider-orb-desktop/releases/latest/download/latest.json";
/// The page a person can download the newest version from by hand.
pub const RELEASES: &str = "https://github.com/spider-rs/spider-orb-desktop/releases/latest";

/// Where an update stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing has been checked yet.
    Idle,
    Checking,
    /// The feed was read and names nothing newer.
    UpToDate,
    Downloading {
        version: Version,
        percent: u8,
    },
    /// Downloaded and checked. It goes in when the app quits or restarts.
    Ready {
        version: Version,
        notes: String,
    },
    /// A newer version is out, and this copy cannot put it in place itself.
    Manual {
        version: Version,
        why: &'static str,
    },
    /// Put in place. The new version runs from the next start.
    Installed {
        version: Version,
    },
    Failed(String),
}

/// What the updater needs to know. [`Options::for_app`] gives the real ones.
#[derive(Debug, Clone)]
pub struct Options {
    pub current: Version,
    /// The running program.
    pub program: PathBuf,
    /// The `APPIMAGE` variable, which an AppImage sets to its own path.
    pub appimage: Option<PathBuf>,
    /// A folder of the app's own, for settings and downloads.
    pub data: PathBuf,
    pub feed: String,
    /// The signature a Mac update must carry.
    pub requirement: String,
    /// Lets tests serve the feed and the download over plain http on this computer.
    pub local_http: bool,
    /// The longest silence from the server before a request is given up.
    pub timeout: Duration,
    /// When the first check runs after the app starts, and how often after that.
    pub first_check: Duration,
    pub every: Duration,
}

impl Options {
    /// The options of the installed app, version `current`. `None` when this system
    /// gives the app nowhere to keep its files.
    pub fn for_app(current: &str) -> Option<Self> {
        let options = Self {
            current: Version::parse(current)?,
            program: std::env::current_exe().ok()?,
            appimage: std::env::var_os("APPIMAGE").map(PathBuf::from),
            data: dirs::data_local_dir()?.join("Spider Orb"),
            feed: FEED.to_owned(),
            requirement: REQUIREMENT.to_owned(),
            local_http: false,
            timeout: Duration::from_secs(30),
            first_check: Duration::from_secs(20),
            every: Duration::from_secs(6 * 60 * 60),
        };
        Some(trial(options))
    }
}

/// A debug build can be pointed at a feed on this computer and told it is older, to
/// try an update by hand. A release build reads neither.
#[cfg(debug_assertions)]
fn trial(mut options: Options) -> Options {
    if let Ok(feed) = std::env::var("SPIDER_ORB_TRIAL_FEED") {
        options.feed = feed;
        options.local_http = true;
        options.first_check = Duration::from_secs(2);
    }
    if let Some(older) = std::env::var("SPIDER_ORB_TRIAL_VERSION")
        .ok()
        .and_then(|text| Version::parse(&text))
    {
        options.current = older;
    }
    options
}

#[cfg(not(debug_assertions))]
fn trial(options: Options) -> Options {
    options
}

/// The updater. Clones share one.
#[derive(Clone)]
pub struct Updater(Arc<Inner>);

struct Inner {
    options: Options,
    place: Result<Place, Blocked>,
    status: ArcSwap<Status>,
    changed: watch::Sender<()>,
    staged: ArcSwapOption<Staged>,
    auto: AtomicBool,
    asks: mpsc::UnboundedSender<()>,
}

impl Updater {
    /// Start checking, on a thread of the updater's own.
    pub fn start(options: Options) -> Self {
        let place = Place::find(&options.program, options.appimage.as_deref());
        Self::start_at(options, place)
    }

    fn start_at(options: Options, place: Result<Place, Blocked>) -> Self {
        let auto = settings(&options.data)
            .get("auto")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let (asks, asked) = mpsc::unbounded_channel();
        let this = Self(Arc::new(Inner {
            options,
            place,
            status: ArcSwap::from_pointee(Status::Idle),
            changed: watch::channel(()).0,
            staged: ArcSwapOption::empty(),
            auto: AtomicBool::new(auto),
            asks,
        }));
        let worker = this.clone();
        let started = std::thread::Builder::new()
            .name("spider-orb-update".into())
            .spawn(move || worker.work(asked));
        if started.is_err() {
            this.set(Status::Failed(
                "Could not start checking for updates.".into(),
            ));
        }
        this
    }

    pub fn status(&self) -> Status {
        (**self.0.status.load()).clone()
    }

    /// Ticks after each change of [`Updater::status`].
    pub fn changes(&self) -> watch::Receiver<()> {
        self.0.changed.subscribe()
    }

    /// Whether updates are downloaded and put in place without being asked for.
    pub fn auto(&self) -> bool {
        self.0.auto.load(Ordering::Acquire)
    }

    pub fn set_auto(&self, auto: bool) {
        self.0.auto.store(auto, Ordering::Release);
        let mut stored = settings(&self.0.options.data);
        stored["auto"] = json!(auto);
        let _ = save_settings(&self.0.options.data, &stored);
        self.0.changed.send_replace(());
        if auto {
            let _ = self.0.asks.send(());
        }
    }

    /// Check now, and download what is found. The person asked, so a failure is shown.
    pub fn check_now(&self) {
        let _ = self.0.asks.send(());
    }

    /// What a person can do when this copy cannot update itself. `None` when it can.
    pub fn blocked(&self) -> Option<Blocked> {
        self.0.place.as_ref().err().copied()
    }

    /// Put a ready update in place as the app quits, if updates go in by themselves.
    /// This is quick: one rename, or starting the installer.
    pub fn install_on_quit(&self) {
        if self.auto() {
            let _ = self.install(false);
        }
    }

    /// Put a ready update in place and start the new version. The caller quits next.
    pub fn install_and_restart(&self) -> Result<(), String> {
        self.install(true)
    }

    fn install(&self, restart: bool) -> Result<(), String> {
        let place = self
            .0
            .place
            .as_ref()
            .map_err(|blocked| blocked.why().to_owned())?;
        let staged = self.0.staged.swap(None).ok_or("No update is ready.")?;
        let Some(_lock) = self.lock() else {
            self.0.staged.store(Some(staged));
            return Err("Another copy of Spider Orb is updating. Try again in a minute.".into());
        };
        match apply::apply(place, &staged, restart) {
            Ok(()) => {
                self.set(Status::Installed {
                    version: staged.version,
                });
                Ok(())
            }
            Err(error) => {
                self.set(Status::Failed(error.clone()));
                Err(error)
            }
        }
    }

    fn set(&self, status: Status) {
        self.0.status.store(Arc::new(status));
        self.0.changed.send_replace(());
    }

    /// One lock for every copy of the app on this account, held while a check, a
    /// download or an install runs. The system lets go of it when its holder ends.
    ///
    /// A program started at the moment the lock is let go of can hold it for a moment
    /// longer, until it has set itself up, so a taken lock is tried for a second.
    fn lock(&self) -> Option<File> {
        let data = &self.0.options.data;
        std::fs::create_dir_all(data).ok()?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data.join("update.lock"))
            .ok()?;
        for _ in 0..20 {
            match file.try_lock() {
                Ok(()) => return Some(file),
                Err(std::fs::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(std::fs::TryLockError::Error(_)) => return None,
            }
        }
        None
    }

    fn downloads(&self) -> PathBuf {
        self.0.options.data.join("updates")
    }

    fn work(self, mut asked: mpsc::UnboundedReceiver<()>) {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            self.set(Status::Failed(
                "Could not start checking for updates.".into(),
            ));
            return;
        };
        runtime.block_on(async {
            if let Some(_lock) = self.lock() {
                apply::clean(self.0.place.as_ref().ok(), &self.downloads());
            }
            let options = &self.0.options;
            // A copy built from source never asks the network by itself.
            let checks_alone = self.0.place != Err(Blocked::Development);
            let mut wait = options.first_check;
            loop {
                let person = tokio::select! {
                    () = tokio::time::sleep(wait) => false,
                    message = asked.recv() => match message {
                        Some(()) => true,
                        None => return,
                    },
                };
                wait = options.every;
                if person || (checks_alone && self.auto()) {
                    self.check(person).await;
                }
            }
        });
    }

    async fn check(&self, person: bool) {
        if matches!(
            self.status(),
            Status::Installed { .. } | Status::Downloading { .. }
        ) {
            return;
        }
        let before = self.status();
        let Some(_lock) = self.lock() else {
            if person {
                let busy = "Another copy of Spider Orb is updating. Try again in a minute.";
                self.set(Status::Failed(busy.into()));
            }
            return;
        };
        self.set(Status::Checking);
        match self.find(person).await {
            Ok(status) => self.set(status),
            Err(error) if person => self.set(Status::Failed(error)),
            // Nobody asked, so a network that is down says nothing. It never says the
            // app is up to date either.
            Err(_) => self.set(before),
        }
    }

    async fn find(&self, person: bool) -> Result<Status, String> {
        let options = &self.0.options;
        let client = fetch::client(options.timeout, options.local_http)?;
        let body = fetch::feed(&client, &options.feed).await?;
        let Some(release) = feed::newer(&body, options.current, options.local_http)? else {
            return Ok(Status::UpToDate);
        };
        let version = release.version;
        let place = match &self.0.place {
            Ok(place) => place,
            Err(blocked) => {
                let why = blocked.why();
                return Ok(Status::Manual { version, why });
            }
        };
        if let Some(staged) = self.0.staged.load_full()
            && staged.version == version
        {
            return Ok(Status::Ready {
                version,
                notes: release.notes,
            });
        }
        // Only a person's own check downloads when updates are off.
        if !self.auto() && !person {
            return Ok(Status::Manual {
                version,
                why: "Choose Check for updates to download it.",
            });
        }
        let staged = self.download(place, &release).await?;
        if let Some(old) = self.0.staged.swap(Some(Arc::new(staged))) {
            apply::clean_one(&old.path);
        }
        Ok(Status::Ready {
            version,
            notes: release.notes,
        })
    }

    async fn download(&self, place: &Place, release: &Release) -> Result<Staged, String> {
        let options = &self.0.options;
        let folder = self
            .downloads()
            .join(format!("{}-{}", release.version, std::process::id()));
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("Could not make room for the download: {error}"))?;
        let name = release.url.rsplit('/').next().unwrap_or("update");
        let file = folder.join(name);
        let client = fetch::client(options.timeout, options.local_http)?;
        let version = release.version;
        let size = release.size;
        self.set(Status::Downloading {
            version,
            percent: 0,
        });
        let last = std::sync::atomic::AtomicU8::new(0);
        let downloaded = fetch::download(&client, release, &file, |got| {
            let percent = (got.saturating_mul(100) / size.max(1)).min(100) as u8;
            if last.swap(percent, Ordering::AcqRel) != percent {
                self.set(Status::Downloading { version, percent });
            }
        })
        .await;
        let staged =
            downloaded.and_then(|()| apply::stage(place, &file, version, &options.requirement));
        // The installer is the staged update on Windows. Elsewhere the copy beside the
        // app is, and the download has done its job.
        if !matches!(place, Place::Windows { .. }) || staged.is_err() {
            let _ = std::fs::remove_dir_all(&folder);
        }
        staged
    }
}

fn settings(data: &Path) -> Value {
    std::fs::read_to_string(data.join("update.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// Written to a draft and renamed, so the file is always whole.
fn save_settings(data: &Path, value: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    let draft = data.join("update.json.new");
    std::fs::write(&draft, value.to_string())?;
    std::fs::rename(&draft, data.join("update.json"))
}

#[cfg(test)]
mod tests;
