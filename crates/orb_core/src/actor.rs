//! The task behind one session. It owns the connection, runs the session's
//! commands in the order they were sent, and keeps the pictures coming.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use spider_browser::protocol::transport::{Transport, TransportOptions};
use spider_browser::{SpiderError, SpiderEventEmitter};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, sleep, sleep_until, timeout};

use crate::entry::{Entry, Msg, Pictures};
use crate::errors::from_sdk;
use crate::events::{self, METER_ID, decode};
use crate::link::Link;
use crate::{Command, Config, LogKind, OrbError, Reply, Request, SessionState};

const PUBLIC_SERVICE: &str = "wss://browser.spider.cloud";
const CONNECT_TIMEOUT_MS: u64 = 30_000;
const COMMAND_TIMEOUT_MS: u64 = 30_000;
const CONNECT_TRIES: u32 = 3;
/// How often the timer looks at the connection, the credits and the address.
const TICK: Duration = Duration::from_millis(500);
/// A side question, such as the page's title, never holds the timer longer than this.
const QUICK: Duration = Duration::from_secs(3);
/// A screencast that shows nothing for this long is taken to be unsupported.
const SCREENCAST_GRACE: Duration = Duration::from_secs(3);
/// The screencast is never acknowledged faster than this, about 15 pictures a second.
const SCREENCAST_GAP: Duration = Duration::from_millis(66);
/// How long a load started by back, forward or reload may take to settle.
const SETTLE: Duration = Duration::from_secs(10);
const READ_PAGE: &str = "JSON.stringify([location.href, document.title])";
const LOOK: &str = include_str!("look.js");

/// How a session came to its end.
enum Outcome {
    Closed,
    Failed(OrbError),
}

/// One place in the count of open sessions, given back when the task ends.
pub(crate) struct Slot(pub(crate) Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) async fn run(
    entry: Arc<Entry>,
    config: Arc<Config>,
    mut queue: mpsc::UnboundedReceiver<Msg>,
    slot: Slot,
) {
    let (fatal, mut fatal_rx) = mpsc::unbounded_channel();
    // The order matters. A stop from the person wins over everything, and the
    // service's own word on why a socket closed wins over the vaguer errors that
    // the same closing causes further down.
    let outcome = tokio::select! {
        biased;
        _ = entry.stop.notified() => Outcome::Closed,
        Some(error) = fatal_rx.recv() => Outcome::Failed(error),
        error = lost(&entry) => Outcome::Failed(error),
        outcome = drive(&entry, &config, &mut queue, &fatal) => outcome,
    };
    finish(&entry, outcome);
    drop(slot);
}

/// Resolves when a socket that was up is up no longer. The SDK reports most drops
/// as events, but a stream that simply ends raises none.
async fn lost(entry: &Entry) -> OrbError {
    loop {
        sleep(TICK / 2).await;
        if !entry.connected.load(Ordering::Acquire) {
            continue;
        }
        let up = entry
            .transport
            .load()
            .as_ref()
            .is_some_and(|transport| transport.is_connected());
        if !up {
            return OrbError::Connection("the connection closed".into());
        }
    }
}

fn finish(entry: &Entry, outcome: Outcome) {
    if let Some(transport) = entry.transport.swap(None) {
        transport.close();
    }
    entry.set_pictures(Pictures::Off);
    entry.set_live(false);
    match outcome {
        Outcome::Closed => {
            entry.update(|snapshot| snapshot.state = SessionState::Closed);
            entry.log(LogKind::Info, "Session closed.");
        }
        Outcome::Failed(error) => {
            let text = entry.scrub(&error.to_string());
            entry.failure.store(Some(Arc::new(error)));
            entry.update(|snapshot| snapshot.state = SessionState::Failed(text.clone()));
            entry.log(LogKind::Error, text);
        }
    }
    entry.mark_ended();
}

async fn drive(
    entry: &Arc<Entry>,
    config: &Config,
    queue: &mut mpsc::UnboundedReceiver<Msg>,
    fatal: &mpsc::UnboundedSender<OrbError>,
) -> Outcome {
    let (conn, acks) = match Conn::open(entry, config, fatal).await {
        Ok(opened) => opened,
        Err(error) => return Outcome::Failed(error),
    };

    // A caller that wants no pictures says so right after opening. Looking for that
    // here saves starting a screencast only to stop it a moment later.
    let mut pending = VecDeque::new();
    let mut live = true;
    match queue.try_recv() {
        Ok(Msg::Command(Command::SetLive(false))) => live = false,
        Ok(first) => pending.push_back(first),
        Err(_) => {}
    }
    conn.set_live(live).await;

    match entry.options().url {
        // Going to `Loading` without passing through `Ready` lets `ready` wait for
        // the first page.
        Some(url) => {
            pending.push_front(Msg::Command(Command::Navigate(url)));
            entry.update(|snapshot| snapshot.state = SessionState::Loading);
        }
        None => entry.update(|snapshot| snapshot.state = SessionState::Ready),
    }

    // Both run in this one task, so a slow page load does not hold up the timer.
    tokio::select! {
        outcome = conn.commands(queue, pending) => outcome,
        never = conn.background(acks) => match never {},
    }
}

/// A live connection: the socket, the protocol session and the tasks that feed it.
struct Conn {
    entry: Arc<Entry>,
    emitter: SpiderEventEmitter,
    transport: Arc<Transport>,
    link: Arc<Link>,
    /// Raw messages to the service, for the one call the protocol session has no
    /// method for.
    out: mpsc::UnboundedSender<String>,
    tasks: Vec<JoinHandle<()>>,
    frame_interval: Duration,
    record: bool,
    born: Instant,
    /// When the screencast last started, in milliseconds since `born`.
    screencast_started: AtomicU64,
}

impl Drop for Conn {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        self.link.destroy();
        self.emitter.remove_all_listeners();
        self.transport.close();
    }
}

impl Conn {
    async fn open(
        entry: &Arc<Entry>,
        config: &Config,
        fatal: &mpsc::UnboundedSender<OrbError>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<i64>), OrbError> {
        let options = entry.options();
        let emitter = SpiderEventEmitter::new();
        events::wire(&emitter, entry, fatal);

        let transport = Transport::new(
            TransportOptions {
                // The SDK writes the key into the address as it is, so it is
                // encoded here. A plain key comes through unchanged.
                api_key: url::form_urlencoded::byte_serialize(config.api_key.as_bytes()).collect(),
                server_url: config
                    .server_url
                    .clone()
                    .unwrap_or_else(|| PUBLIC_SERVICE.to_string()),
                browser: options.browser.as_str().to_string(),
                url: options.url.as_deref().and_then(with_scheme),
                captcha: Some(options.captcha.as_str().to_string()),
                stealth_level: u32::from(options.stealth),
                connect_timeout_ms: CONNECT_TIMEOUT_MS,
                command_timeout_ms: COMMAND_TIMEOUT_MS,
                hedge: false,
                record: options.record,
                // The other mode is tuned for reading text and may skip the full
                // render that a picture of the page needs.
                mode: Some("cua".to_string()),
                country: options.country.clone(),
                proxy_url: None,
            },
            emitter.clone(),
        );
        entry.transport.store(Some(Arc::clone(&transport)));
        connect(entry, &transport).await?;
        entry.connected.store(true, Ordering::Release);

        let mut incoming = transport.take_message_rx().await.ok_or_else(|| {
            OrbError::Other("The connection could not be set up. Open the session again.".into())
        })?;
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        let link = Arc::new(Link::new(out.clone(), COMMAND_TIMEOUT_MS));

        let relay = {
            let transport = Arc::clone(&transport);
            tokio::spawn(async move {
                while let Some(text) = outgoing.recv().await {
                    if transport.send(text).is_err() {
                        break;
                    }
                }
            })
        };
        let router = {
            let (entry, link) = (Arc::clone(entry), Arc::clone(&link));
            tokio::spawn(async move {
                while let Some(text) = incoming.recv().await {
                    if !events::intercept(&entry, &text) {
                        link.handle_message(&text);
                    }
                }
            })
        };

        // From here on, dropping `conn` closes everything opened above.
        let conn = Conn {
            entry: Arc::clone(entry),
            emitter,
            transport,
            link,
            out,
            tasks: vec![relay, router],
            frame_interval: config.frame_interval,
            record: options.record,
            born: Instant::now(),
            screencast_started: AtomicU64::new(0),
        };
        conn.link
            .attach()
            .await
            .map_err(|error| conn.fault(error))?;
        let acks = conn.listen();

        let (width, height) = options.viewport;
        if let Err(error) = conn.link.set_viewport(width, height).await {
            entry.log(
                LogKind::Info,
                format!("Could not set the page size: {}", conn.fault(error)),
            );
        }
        let browser = conn.browser_name().await;
        entry.update(|snapshot| snapshot.browser = browser.clone());
        entry.log(LogKind::Info, format!("Connected. Browser: {browser}."));
        Ok((conn, acks))
    }

    fn fault(&self, error: SpiderError) -> OrbError {
        from_sdk(error, self.entry.key())
    }

    /// The browser's name for the person. When the service was left to choose, the
    /// SDK does not learn what it chose, so the browser is asked.
    async fn browser_name(&self) -> String {
        let asked = self.entry.options().browser;
        if asked != crate::Browser::Auto {
            return asked.as_str().to_string();
        }
        let product = timeout(QUICK, self.link.product()).await.ok().flatten();
        match product {
            Some(name) if name.to_ascii_lowercase().contains("chrome") => "chrome".to_string(),
            _ => asked.as_str().to_string(),
        }
    }

    /// Hear what the page does on its own. Returns the screencast pictures that
    /// are waiting to be acknowledged.
    fn listen(&self) -> mpsc::UnboundedReceiver<i64> {
        let (acks, waiting) = mpsc::unbounded_channel();

        let entry = Arc::clone(&self.entry);
        self.link.on(
            "Page.screencastFrame",
            Arc::new(move |params| {
                // A picture that arrives after pictures were stopped is dropped and
                // not acknowledged, and the browser sends no more until it is.
                if !entry.live() || entry.pictures() != Pictures::Screencast {
                    return;
                }
                entry.screencast_seen.store(true, Ordering::Release);
                if let Some(bytes) = params.get("data").and_then(Value::as_str).and_then(decode) {
                    let side = |name: &str| {
                        let value = params.get("metadata")?.get(name)?.as_f64()?;
                        (value >= 1.0).then_some(value as u32)
                    };
                    entry.put_frame(bytes, side("deviceWidth").zip(side("deviceHeight")));
                }
                if let Some(session) = params.get("sessionId").and_then(Value::as_i64) {
                    let _ = acks.send(session);
                }
            }),
        );

        let entry = Arc::clone(&self.entry);
        self.link.on(
            "Page.frameNavigated",
            Arc::new(move |params| {
                let Some(frame) = params.get("frame") else {
                    return;
                };
                // Only the top frame's address is the page's address.
                if frame
                    .get("parentId")
                    .is_some_and(|parent| !parent.is_null())
                {
                    return;
                }
                if let Some(url) = frame.get("url").and_then(Value::as_str) {
                    let url = shown(url);
                    entry.update(|snapshot| snapshot.url = url.clone());
                }
                // The title is not in the event, so the timer reads it.
                entry.refresh_ticks.fetch_max(2, Ordering::AcqRel);
            }),
        );

        let entry = Arc::clone(&self.entry);
        self.link.on(
            "Page.navigatedWithinDocument",
            Arc::new(move |_| {
                entry.refresh_ticks.fetch_max(1, Ordering::AcqRel);
            }),
        );
        waiting
    }

    /// Run queued work in order until the session is closed.
    async fn commands(
        &self,
        queue: &mut mpsc::UnboundedReceiver<Msg>,
        mut pending: VecDeque<Msg>,
    ) -> Outcome {
        loop {
            let next = match pending.pop_front() {
                Some(next) => Some(next),
                None => queue.recv().await,
            };
            match next {
                None => return Outcome::Closed,
                Some(Msg::Command(Command::Close)) => {
                    self.last_meter().await;
                    return Outcome::Closed;
                }
                Some(Msg::Command(command)) => {
                    if let Err(error) = self.run(command).await {
                        self.entry.log(LogKind::Error, error.to_string());
                    }
                }
                Some(Msg::Run(command, reply)) => {
                    let result = self.run(command).await;
                    if let Err(error) = &result {
                        self.entry.log(LogKind::Error, error.to_string());
                    }
                    let _ = reply.send(result);
                }
                Some(Msg::Request(request, reply)) => {
                    let _ = reply.send(self.answer(request).await);
                }
            }
        }
    }

    async fn run(&self, command: Command) -> Result<(), OrbError> {
        let entry = &self.entry;
        match command {
            Command::Navigate(address) => self.navigate(&address).await,
            Command::Back => self.travel(-1).await,
            Command::Forward => self.travel(1).await,
            Command::Reload => {
                entry.update(|snapshot| snapshot.state = SessionState::Loading);
                let result = self.link.reload().await;
                self.settle().await;
                result.map_err(|error| self.fault(error))
            }
            Command::Click { x, y } => {
                entry.set_pointer(x, y);
                let result = self.link.click(x, y).await;
                self.after_input();
                result.map_err(|error| self.fault(error))
            }
            Command::DoubleClick { x, y } => {
                entry.set_pointer(x, y);
                let result = self.link.second_click(x, y).await;
                self.after_input();
                result.map_err(|error| self.fault(error))
            }
            Command::Hover { x, y } => {
                entry.set_pointer(x, y);
                self.link
                    .hover(x, y)
                    .await
                    .map_err(|error| self.fault(error))
            }
            Command::Type(text) => self
                .link
                .insert_text(&text)
                .await
                .map_err(|error| self.fault(error)),
            Command::Key(key) => {
                let result = self.link.press_key(&key).await;
                self.after_input();
                result.map_err(|error| self.fault(error))
            }
            Command::Scroll { dx, dy } => {
                let (x, y) = entry.pointer();
                self.link
                    .scroll(x, y, dx, dy)
                    .await
                    .map_err(|error| self.fault(error))
            }
            Command::Resize { width, height } => {
                self.link
                    .set_viewport(width, height)
                    .await
                    .map_err(|error| self.fault(error))?;
                entry.set_viewport(width, height);
                entry.set_pointer(f64::from(width) / 2.0, f64::from(height) / 2.0);
                // The screencast was started for the old size.
                if entry.pictures() == Pictures::Screencast {
                    self.stop_pictures().await;
                    self.start_pictures().await;
                }
                Ok(())
            }
            Command::SetLive(live) => {
                self.set_live(live).await;
                Ok(())
            }
            // Taken out of the queue before it gets here.
            Command::Close => Ok(()),
        }
    }

    async fn answer(&self, request: Request) -> Result<Reply, OrbError> {
        match request {
            Request::Html => self
                .link
                .html()
                .await
                .map(Reply::Html)
                .map_err(|error| self.fault(error)),
            Request::Screenshot => {
                let picture = self
                    .link
                    .screenshot()
                    .await
                    .map_err(|error| self.fault(error))?;
                decode(&picture)
                    .map(Reply::Screenshot)
                    .ok_or_else(|| OrbError::Other("The screenshot could not be read.".into()))
            }
            Request::Scrape => self
                .link
                .command("Spider.scrape", json!({ "aiFallback": true }))
                .await
                .map(Reply::Scrape)
                .map_err(|error| match self.fault(error) {
                    // The service's own text for this talks about SDK options the
                    // person never set. Say what they can do about it.
                    OrbError::Other(text) if text.contains("AI Studio") => OrbError::Other(
                        "Reading data off a page without selectors needs an AI Studio plan \
                         on your Spider account."
                            .into(),
                    ),
                    other => other,
                }),
            Request::Look => self.look().await.map(Reply::Look),
            Request::View => {
                let picture = self
                    .link
                    .live_picture()
                    .await
                    .map_err(|error| self.fault(error))?;
                decode(&picture)
                    .map(Reply::View)
                    .ok_or_else(|| OrbError::Other("The picture could not be read.".into()))
            }
        }
    }

    /// Read the page once it has loaded. A click can start a load between the wait and
    /// the reading, which ends the reading, so it is tried a second time.
    async fn look(&self) -> Result<Value, OrbError> {
        let unread = || OrbError::Other("The page could not be read.".into());
        let mut tries = 0;
        loop {
            tries += 1;
            self.loaded().await;
            match self.link.evaluate(LOOK).await {
                Ok(value) => {
                    let text = value.as_str().ok_or_else(unread)?;
                    return serde_json::from_str(text).map_err(|_| unread());
                }
                Err(error) if tries >= 2 => return Err(self.fault(error)),
                Err(_) => sleep(Duration::from_millis(300)).await,
            }
        }
    }

    async fn navigate(&self, address: &str) -> Result<(), OrbError> {
        let entry = &self.entry;
        // Every line about a load is written before the session goes back to
        // `Ready`, so whoever waits for `Ready` finds the outcome in the log.
        let Some(url) = with_scheme(address) else {
            let error = OrbError::Navigation("there is no address to load".into());
            entry.log(LogKind::Error, error.to_string());
            entry.load_failure.store(Some(Arc::new(error)));
            entry.update(|snapshot| {
                if snapshot.state == SessionState::Loading {
                    snapshot.state = SessionState::Ready;
                }
            });
            return Ok(());
        };
        entry.load_failure.store(None);
        entry.log(LogKind::Navigation, format!("Loading {url}"));
        entry.update(|snapshot| {
            snapshot.state = SessionState::Loading;
            snapshot.url = url.clone();
        });
        let result = self.link.navigate(&url).await;
        self.read_page().await;
        match result {
            Ok(()) => {
                let snapshot = entry.snapshot();
                let name = if snapshot.title.is_empty() {
                    snapshot.url
                } else {
                    snapshot.title
                };
                entry.log(LogKind::Navigation, format!("Loaded {name}"));
            }
            Err(error) => {
                let error = self.fault(error);
                entry.log(LogKind::Error, error.to_string());
                entry.load_failure.store(Some(Arc::new(error)));
            }
        }
        self.await_screencast();
        entry.update(|snapshot| snapshot.state = SessionState::Ready);
        Ok(())
    }

    /// Go back (-1) or forward (1) in the session's history. The page's own
    /// `history.back()` is not used: the service's browser does not load a page for it.
    async fn travel(&self, step: i64) -> Result<(), OrbError> {
        let history = self
            .link
            .command("Page.getNavigationHistory", json!({}))
            .await
            .map_err(|error| self.fault(error))?;
        let entry = history
            .get("currentIndex")
            .and_then(Value::as_i64)
            .and_then(|at| usize::try_from(at + step).ok())
            .and_then(|to| history.get("entries")?.get(to));
        // A session starts on a blank page, which is nowhere to go back to.
        let id = entry
            .filter(|entry| entry.get("url").and_then(Value::as_str) != Some("about:blank"))
            .and_then(|entry| entry.get("id"));
        let Some(id) = id else {
            return Err(OrbError::Other(
                if step < 0 {
                    "There is no page to go back to."
                } else {
                    "There is no page to go forward to."
                }
                .into(),
            ));
        };
        self.entry
            .update(|snapshot| snapshot.state = SessionState::Loading);
        let result = self
            .link
            .command("Page.navigateToHistoryEntry", json!({ "entryId": id }))
            .await;
        self.settle().await;
        result.map(drop).map_err(|error| self.fault(error))
    }

    /// Wait for a load that the browser started on its own, then read the page.
    async fn settle(&self) {
        sleep(Duration::from_millis(100)).await;
        self.loaded().await;
        self.read_page().await;
        self.await_screencast();
        self.entry
            .update(|snapshot| snapshot.state = SessionState::Ready);
    }

    /// Wait until the page says it has loaded, or until it has had long enough.
    async fn loaded(&self) {
        let deadline = Instant::now() + SETTLE;
        while Instant::now() < deadline {
            let state = timeout(QUICK, self.link.evaluate("document.readyState")).await;
            match state {
                Ok(Ok(value)) if value.as_str() != Some("complete") => {
                    sleep(Duration::from_millis(150)).await;
                }
                _ => break,
            }
        }
    }

    /// Give the screencast its full grace from now. A page that is still loading has
    /// nothing to show, and that says nothing about whether the browser can do it.
    fn await_screencast(&self) {
        self.screencast_started
            .store(self.born.elapsed().as_millis() as u64, Ordering::Release);
    }

    /// A click or a key can start a load. The timer re-reads the page for the next
    /// few ticks to catch where it ends up.
    fn after_input(&self) {
        self.entry.refresh_ticks.fetch_max(6, Ordering::AcqRel);
    }

    /// Read the page's address and title into the snapshot.
    async fn read_page(&self) {
        let Ok(Ok(value)) = timeout(QUICK, self.link.evaluate(READ_PAGE)).await else {
            return;
        };
        let Some((url, title)) = value
            .as_str()
            .and_then(|text| serde_json::from_str::<(String, String)>(text).ok())
        else {
            return;
        };
        let url = shown(&url);
        self.entry.update(|snapshot| {
            snapshot.url = url.clone();
            snapshot.title = title.clone();
        });
    }

    async fn set_live(&self, live: bool) {
        if live == self.entry.live() {
            return;
        }
        self.entry.set_live(live);
        if live {
            self.start_pictures().await;
        } else {
            self.stop_pictures().await;
        }
    }

    async fn start_pictures(&self) {
        let entry = &self.entry;
        // A recorded session already has a screencast running for the recording.
        // Starting and stopping another could cut the recording short, so those
        // sessions take screenshots until the recording's own pictures arrive.
        if self.record {
            entry.set_pictures(Pictures::Polling);
            return;
        }
        let (width, height) = entry.viewport();
        entry.screencast_seen.store(false, Ordering::Release);
        self.await_screencast();
        // Set before the call, because the first picture can beat the answer.
        entry.set_pictures(Pictures::Screencast);
        let started = self
            .link
            .command(
                "Page.startScreencast",
                json!({
                    "format": "jpeg",
                    "quality": 70,
                    "maxWidth": width,
                    "maxHeight": height,
                    "everyNthFrame": 1,
                }),
            )
            .await;
        if started.is_err() && entry.pictures() == Pictures::Screencast {
            entry.set_pictures(Pictures::Polling);
        }
    }

    async fn stop_pictures(&self) {
        let was = self.entry.pictures();
        self.entry.set_pictures(Pictures::Off);
        if was == Pictures::Screencast {
            let _ = timeout(QUICK, self.link.command("Page.stopScreencast", json!({}))).await;
        }
    }

    /// The timer, the screencast acknowledgements and the screenshot fallback.
    async fn background(&self, mut acks: mpsc::UnboundedReceiver<i64>) -> Infallible {
        let entry = &self.entry;
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut ticks = 0u64;
        let gap = SCREENCAST_GAP.min(self.frame_interval);
        let mut next_ack = Instant::now();
        let mut next_poll = Instant::now();
        loop {
            let polling = entry.live() && entry.pictures() == Pictures::Polling;
            tokio::select! {
                _ = tick.tick() => {
                    ticks += 1;
                    self.on_tick(ticks).await;
                }
                Some(session) = acks.recv() => {
                    // The browser sends the next picture only after this, so the
                    // wait here is what sets the pace.
                    sleep_until(next_ack).await;
                    next_ack = Instant::now() + gap;
                    if entry.live() && entry.pictures() == Pictures::Screencast {
                        let ack = json!({ "sessionId": session });
                        let _ = timeout(QUICK, self.link.command("Page.screencastFrameAck", ack)).await;
                    }
                }
                _ = sleep_until(next_poll), if polling => {
                    self.poll_picture().await;
                    next_poll = Instant::now() + self.frame_interval;
                }
            }
        }
    }

    async fn on_tick(&self, ticks: u64) {
        let entry = &self.entry;
        self.read_meters();

        let after_input = entry
            .refresh_ticks
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        let routine = entry.live() && ticks.is_multiple_of(4);
        // During a load the address is the one being loaded, and the page would
        // still report the old one.
        if (after_input || routine) && entry.state() == SessionState::Ready {
            self.read_page().await;
        }

        if ticks.is_multiple_of(10) {
            self.ask_meter();
        }

        let started = Duration::from_millis(self.screencast_started.load(Ordering::Acquire));
        if entry.live()
            && entry.state() == SessionState::Ready
            && entry.pictures() == Pictures::Screencast
            && !entry.screencast_seen.load(Ordering::Acquire)
            && self.born.elapsed().saturating_sub(started) > SCREENCAST_GRACE
        {
            self.stop_pictures().await;
            entry.set_pictures(Pictures::Polling);
        }
    }

    async fn poll_picture(&self) {
        let entry = &self.entry;
        let Ok(Ok(picture)) = timeout(QUICK * 3, self.link.live_picture()).await else {
            return;
        };
        // Pictures may have been stopped while this one was on its way.
        if entry.live()
            && entry.pictures() == Pictures::Polling
            && let Some(bytes) = decode(&picture)
        {
            entry.put_frame(bytes, None);
        }
    }

    /// Copy what the transport knows about stealth and credits into the snapshot.
    fn read_meters(&self) {
        let entry = &self.entry;
        let level = self.transport.get_stealth_level().min(3) as u8;
        let left = self.transport.upgrade_credits();
        let used = self.transport.session_credits_used();
        if entry.snapshot().stealth_level != level {
            entry.log(
                LogKind::Stealth,
                format!("The session is now at level {level}."),
            );
        }
        entry.update(|snapshot| {
            snapshot.stealth_level = level;
            snapshot.credits_left = left.or(snapshot.credits_left);
            snapshot.credits_used = used.or(snapshot.credits_used);
        });
    }

    /// Ask what the session has cost so far. The answer is picked out of the
    /// incoming messages by its id.
    fn ask_meter(&self) {
        let question = json!({ "id": METER_ID, "method": "Spider.getMetering", "params": {} });
        let _ = self.out.send(question.to_string());
    }

    /// One last cost reading before a session the person closed goes away.
    async fn last_meter(&self) {
        self.ask_meter();
        let _ = timeout(Duration::from_millis(750), self.entry.metered.notified()).await;
    }
}

/// Connect, trying again when the network, and not the key, is the trouble.
async fn connect(entry: &Entry, transport: &Arc<Transport>) -> Result<(), OrbError> {
    let mut tries = 0;
    loop {
        tries += 1;
        // One try per call: the SDK's own retry also repeats a refused key.
        let error = match transport.connect(1).await {
            Ok(()) => return Ok(()),
            Err(error) => from_sdk(error, entry.key()),
        };
        let worth_another = matches!(error, OrbError::Connection(_) | OrbError::Timeout);
        if !worth_another || tries >= CONNECT_TRIES {
            return Err(error);
        }
        entry.log(LogKind::Retry, "Could not connect. Trying again.");
        sleep(Duration::from_millis(500 * u64::from(tries))).await;
    }
}

/// An address as the browser needs it. One without a scheme gets `https://`.
/// `None` when there is nothing to load.
pub(crate) fn with_scheme(address: &str) -> Option<String> {
    let address = address.trim();
    if address.is_empty() {
        return None;
    }
    let lower = address.to_ascii_lowercase();
    let schemeless_kind = ["about:", "data:", "blob:", "view-source:"]
        .iter()
        .any(|prefix| lower.starts_with(prefix));
    // `localhost:3000` has a colon and no scheme, so a scheme is only taken as one
    // when `//` follows it.
    let has_scheme = lower.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_lowercase())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if schemeless_kind || has_scheme {
        Some(address.to_string())
    } else {
        Some(format!("https://{address}"))
    }
}

/// The address to show. A blank page has none.
fn shown(url: &str) -> String {
    if url == "about:blank" {
        String::new()
    } else {
        url.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_without_a_scheme_gets_https() {
        let scheme = |address: &str| with_scheme(address).unwrap();
        assert_eq!(scheme("example.com"), "https://example.com");
        assert_eq!(scheme("  example.com/a?b=1  "), "https://example.com/a?b=1");
        assert_eq!(scheme("localhost:3000"), "https://localhost:3000");
        assert_eq!(
            scheme("example.com/?next=http://other.test"),
            "https://example.com/?next=http://other.test"
        );
    }

    #[test]
    fn an_address_with_a_scheme_is_left_alone() {
        let scheme = |address: &str| with_scheme(address).unwrap();
        assert_eq!(scheme("http://example.com"), "http://example.com");
        assert_eq!(scheme("HTTPS://Example.com"), "HTTPS://Example.com");
        assert_eq!(scheme("about:blank"), "about:blank");
        assert_eq!(scheme("data:text/html,hi"), "data:text/html,hi");
    }

    #[test]
    fn an_empty_address_is_nothing_to_load() {
        assert_eq!(with_scheme(""), None);
        assert_eq!(with_scheme("   "), None);
    }
}
