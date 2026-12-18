//! What the app knows about one session. A session's task writes here, and the
//! window and the local API read from here without waiting on that task.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::SystemTime;

use arc_swap::{ArcSwap, ArcSwapOption};
use spider_browser::protocol::transport::Transport;
use tokio::sync::{Notify, mpsc, oneshot, watch};

use crate::errors::scrub;
use crate::{
    Command, Frame, FrameFormat, LogEntry, LogKind, OrbError, Reply, Request, SessionId,
    SessionOptions, SessionSnapshot, SessionState, Update,
};

/// The log keeps this many lines and drops the oldest beyond it.
pub(crate) const LOG_LINES: usize = 500;

/// What a session's task takes from its queue, in the order sent.
pub(crate) enum Msg {
    Command(Command),
    /// A command whose outcome somebody waits for.
    Run(Command, oneshot::Sender<Result<(), OrbError>>),
    Request(Request, oneshot::Sender<Result<Reply, OrbError>>),
}

/// Where live pictures come from at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Pictures {
    Off = 0,
    /// The browser pushes a picture whenever the page changes.
    Screencast = 1,
    /// A screenshot is asked for on a timer.
    Polling = 2,
    /// The service sends the pictures it is already taking for a recording.
    Recording = 3,
}

/// Everyone who asked to hear about changes.
pub(crate) struct Hub {
    listeners: ArcSwap<Vec<mpsc::UnboundedSender<Update>>>,
}

impl Hub {
    pub(crate) fn new() -> Self {
        Self {
            listeners: ArcSwap::from_pointee(Vec::new()),
        }
    }

    pub(crate) fn emit(&self, update: Update) {
        for listener in self.listeners.load().iter() {
            let _ = listener.send(update);
        }
    }

    pub(crate) fn subscribe(&self) -> mpsc::UnboundedReceiver<Update> {
        let (tx, rx) = mpsc::unbounded_channel();
        // Listeners whose receiver is gone are dropped here, so the list does not
        // grow with every window that ever subscribed.
        self.listeners.rcu(|current| {
            let mut next: Vec<_> = current
                .iter()
                .filter(|listener| !listener.is_closed())
                .cloned()
                .collect();
            next.push(tx.clone());
            next
        });
        rx
    }

    /// Drop every listener, which ends their streams.
    pub(crate) fn close(&self) {
        self.listeners.store(Arc::new(Vec::new()));
    }
}

pub(crate) struct Entry {
    pub(crate) id: SessionId,
    hub: Arc<Hub>,
    /// The key, kept only to strip it from text.
    key: Box<str>,
    snapshot: ArcSwap<SessionSnapshot>,
    log: ArcSwap<VecDeque<Arc<LogEntry>>>,
    frame: ArcSwapOption<Frame>,
    frame_seq: AtomicU64,
    /// Why the session failed, kept typed so `ready` can hand back the real error.
    pub(crate) failure: ArcSwapOption<OrbError>,
    /// Why the last address did not load. Empty while one loads and once one has.
    pub(crate) load_failure: ArcSwapOption<OrbError>,
    pub(crate) queue: mpsc::UnboundedSender<Msg>,
    /// Ends the session at once, ahead of anything still queued.
    pub(crate) stop: Notify,
    pub(crate) transport: ArcSwapOption<Transport>,
    /// True once the socket has been up, so a later "not connected" means it dropped.
    pub(crate) connected: AtomicBool,
    changed: watch::Sender<()>,
    /// Opened by a program, which goes by positions on the page. See
    /// [`crate::Sessions::open_for_program`].
    pub(crate) by_program: AtomicBool,
    live: AtomicBool,
    pictures: AtomicU8,
    /// Whether the screencast has delivered anything since it was last started.
    pub(crate) screencast_seen: AtomicBool,
    viewport: AtomicU64,
    pointer_x: AtomicU64,
    pointer_y: AtomicU64,
    /// How many more timer ticks should re-read the address and title. Set after
    /// input, because a click can start a load that finishes a little later.
    pub(crate) refresh_ticks: AtomicU8,
    /// Wakes whoever waits for a metering answer.
    pub(crate) metered: Notify,
    ended: AtomicBool,
    removed: AtomicBool,
    removed_told: AtomicBool,
}

impl Entry {
    pub(crate) fn new(
        id: SessionId,
        options: SessionOptions,
        queue: mpsc::UnboundedSender<Msg>,
        hub: Arc<Hub>,
        key: &str,
    ) -> Self {
        let (width, height) = options.viewport;
        let snapshot = SessionSnapshot {
            id,
            state: SessionState::Connecting,
            url: String::new(),
            title: String::new(),
            browser: options.browser.as_str().to_string(),
            stealth_level: options.stealth,
            credits_used: None,
            credits_left: None,
            options,
            opened_at: SystemTime::now(),
            live: false,
            busy: false,
            frame_seq: 0,
        };
        Self {
            id,
            hub,
            key: key.into(),
            snapshot: ArcSwap::from_pointee(snapshot),
            log: ArcSwap::from_pointee(VecDeque::new()),
            frame: ArcSwapOption::empty(),
            frame_seq: AtomicU64::new(0),
            failure: ArcSwapOption::empty(),
            load_failure: ArcSwapOption::empty(),
            queue,
            stop: Notify::new(),
            transport: ArcSwapOption::empty(),
            connected: AtomicBool::new(false),
            changed: watch::channel(()).0,
            by_program: AtomicBool::new(false),
            live: AtomicBool::new(false),
            pictures: AtomicU8::new(Pictures::Off as u8),
            screencast_seen: AtomicBool::new(false),
            viewport: AtomicU64::new(pack(width, height)),
            pointer_x: AtomicU64::new((f64::from(width) / 2.0).to_bits()),
            pointer_y: AtomicU64::new((f64::from(height) / 2.0).to_bits()),
            refresh_ticks: AtomicU8::new(0),
            metered: Notify::new(),
            ended: AtomicBool::new(false),
            removed: AtomicBool::new(false),
            removed_told: AtomicBool::new(false),
        }
    }

    pub(crate) fn scrub(&self, text: &str) -> String {
        scrub(text, &self.key)
    }

    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    pub(crate) fn snapshot(&self) -> SessionSnapshot {
        let mut snapshot = SessionSnapshot::clone(&self.snapshot.load());
        // Kept outside the snapshot so that a new picture does not copy it.
        snapshot.frame_seq = self.frame_seq.load(Ordering::Acquire);
        snapshot
    }

    pub(crate) fn state(&self) -> SessionState {
        self.snapshot.load().state.clone()
    }

    pub(crate) fn options(&self) -> SessionOptions {
        self.snapshot.load().options.clone()
    }

    /// Change the snapshot. Listeners hear about it only when something differs.
    pub(crate) fn update(&self, change: impl Fn(&mut SessionSnapshot)) {
        let mut differs = false;
        self.snapshot.rcu(|current| {
            let mut next = SessionSnapshot::clone(current);
            change(&mut next);
            differs = next != **current;
            next
        });
        if differs {
            self.changed.send_replace(());
            self.hub.emit(Update::Changed(self.id));
        }
    }

    /// A receiver that wakes on every snapshot change.
    pub(crate) fn watch(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub(crate) fn log(&self, kind: LogKind, text: impl AsRef<str>) {
        let line = Arc::new(LogEntry {
            at: SystemTime::now(),
            kind,
            text: self.scrub(text.as_ref()),
        });
        self.log.rcu(|current| {
            let mut next = VecDeque::clone(current);
            // The cost is told every few seconds. One running line keeps it from
            // pushing everything else out of the log.
            if kind == LogKind::Metering
                && next
                    .back()
                    .is_some_and(|last| last.kind == LogKind::Metering)
            {
                next.pop_back();
            }
            next.push_back(Arc::clone(&line));
            while next.len() > LOG_LINES {
                next.pop_front();
            }
            next
        });
        self.hub.emit(Update::Log(self.id));
    }

    pub(crate) fn log_lines(&self) -> Vec<LogEntry> {
        self.log
            .load()
            .iter()
            .map(|line| LogEntry::clone(line))
            .collect()
    }

    pub(crate) fn frame(&self) -> Option<Arc<Frame>> {
        self.frame.load_full()
    }

    /// Keep a picture as the newest one. Bytes that are neither JPEG nor PNG are
    /// dropped, since the window could not draw them.
    pub(crate) fn put_frame(&self, bytes: Vec<u8>, size: Option<(u32, u32)>) {
        let format = if bytes.starts_with(&[0xFF, 0xD8]) {
            FrameFormat::Jpeg
        } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            FrameFormat::Png
        } else {
            return;
        };
        let (width, height) = size
            .filter(|(width, height)| *width > 0 && *height > 0)
            .unwrap_or_else(|| self.viewport());
        let seq = self.frame_seq.fetch_add(1, Ordering::AcqRel) + 1;
        self.frame.store(Some(Arc::new(Frame {
            seq,
            format,
            bytes: bytes.into(),
            width,
            height,
        })));
        self.hub.emit(Update::Frame(self.id));
    }

    pub(crate) fn frame_number(&self) -> u64 {
        self.frame_seq.load(Ordering::Acquire)
    }

    pub(crate) fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub(crate) fn set_live(&self, live: bool) {
        self.live.store(live, Ordering::Release);
        self.update(|snapshot| snapshot.live = live);
    }

    pub(crate) fn pictures(&self) -> Pictures {
        match self.pictures.load(Ordering::Acquire) {
            1 => Pictures::Screencast,
            2 => Pictures::Polling,
            3 => Pictures::Recording,
            _ => Pictures::Off,
        }
    }

    pub(crate) fn set_pictures(&self, pictures: Pictures) {
        self.pictures.store(pictures as u8, Ordering::Release);
    }

    pub(crate) fn viewport(&self) -> (u32, u32) {
        unpack(self.viewport.load(Ordering::Acquire))
    }

    pub(crate) fn set_viewport(&self, width: u32, height: u32) {
        self.viewport.store(pack(width, height), Ordering::Release);
        self.update(|snapshot| snapshot.options.viewport = (width, height));
    }

    /// Where the pointer was last put. A scroll happens under it.
    pub(crate) fn pointer(&self) -> (f64, f64) {
        (
            f64::from_bits(self.pointer_x.load(Ordering::Acquire)),
            f64::from_bits(self.pointer_y.load(Ordering::Acquire)),
        )
    }

    pub(crate) fn set_pointer(&self, x: f64, y: f64) {
        self.pointer_x.store(x.to_bits(), Ordering::Release);
        self.pointer_y.store(y.to_bits(), Ordering::Release);
    }

    pub(crate) fn set_credits_used(&self, credits: f64) {
        self.update(|snapshot| snapshot.credits_used = Some(credits));
    }

    /// Ask the session to end now, and cut its socket without waiting for the task.
    pub(crate) fn shut(&self) {
        // The stop goes first. Cutting the socket first would let the task see a
        // dropped connection and report a failure in place of a close.
        self.stop.notify_one();
        if let Some(transport) = self.transport.load_full() {
            transport.close();
        }
    }

    /// Called by the session's task as its last act.
    pub(crate) fn mark_ended(&self) {
        self.hub.emit(Update::Ended(self.id));
        self.ended.store(true, Ordering::SeqCst);
        if self.removed.load(Ordering::SeqCst) {
            self.tell_removed();
        }
    }

    /// Called when the session is forgotten. `Removed` always follows `Ended`, so
    /// it is held back until the task has finished.
    pub(crate) fn mark_removed(&self) {
        self.removed.store(true, Ordering::SeqCst);
        if self.ended.load(Ordering::SeqCst) {
            self.tell_removed();
        }
    }

    fn tell_removed(&self) {
        if !self.removed_told.swap(true, Ordering::SeqCst) {
            self.hub.emit(Update::Removed(self.id));
        }
    }
}

fn pack(width: u32, height: u32) -> u64 {
    (u64::from(width) << 32) | u64::from(height)
}

fn unpack(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, packed as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str) -> (Entry, mpsc::UnboundedReceiver<Update>) {
        let hub = Arc::new(Hub::new());
        let updates = hub.subscribe();
        let (queue, _) = mpsc::unbounded_channel();
        let entry = Entry::new(SessionId(1), SessionOptions::default(), queue, hub, key);
        (entry, updates)
    }

    #[test]
    fn the_log_keeps_the_newest_500_lines() {
        let (entry, _updates) = entry("key");
        for n in 0..LOG_LINES + 25 {
            entry.log(LogKind::Info, format!("line {n}"));
        }
        let lines = entry.log_lines();
        assert_eq!(lines.len(), 500);
        assert_eq!(lines[0].text, "line 25");
        assert_eq!(lines[499].text, "line 524");
    }

    #[test]
    fn the_cost_takes_one_line_until_something_else_happens() {
        let (entry, _updates) = entry("key");
        entry.log(LogKind::Metering, "1 credit");
        entry.log(LogKind::Metering, "2 credits");
        entry.log(LogKind::Navigation, "Loading");
        entry.log(LogKind::Metering, "3 credits");
        let lines: Vec<_> = entry
            .log_lines()
            .into_iter()
            .map(|line| line.text)
            .collect();
        assert_eq!(lines, ["2 credits", "Loading", "3 credits"]);
    }

    #[test]
    fn a_log_line_never_holds_the_key() {
        let (entry, _updates) = entry("sk-secret");
        entry.log(
            LogKind::Error,
            "failed at ws://x/v1/browser?token=sk-secret",
        );
        assert_eq!(
            entry.log_lines()[0].text,
            "failed at ws://x/v1/browser?token=***"
        );
    }

    #[test]
    fn only_a_real_change_is_announced() {
        let (entry, mut updates) = entry("key");
        entry.update(|snapshot| snapshot.title = "One".into());
        entry.update(|snapshot| snapshot.title = "One".into());
        assert_eq!(updates.try_recv().ok(), Some(Update::Changed(SessionId(1))));
        assert!(updates.try_recv().is_err());
    }

    #[test]
    fn only_pictures_the_window_can_draw_are_kept() {
        let (entry, mut updates) = entry("key");
        entry.put_frame(b"GIF89a".to_vec(), None);
        assert!(entry.frame().is_none());
        entry.put_frame(vec![0xFF, 0xD8, 0xFF], Some((640, 400)));
        entry.put_frame(vec![0x89, b'P', b'N', b'G'], None);
        let frame = entry.frame().unwrap();
        assert_eq!(frame.seq, 2);
        assert_eq!(frame.format, FrameFormat::Png);
        // With no size given, the page's own size is used.
        assert_eq!((frame.width, frame.height), (1280, 800));
        assert_eq!(entry.snapshot().frame_seq, 2);
        assert_eq!(updates.try_recv().ok(), Some(Update::Frame(SessionId(1))));
    }

    #[test]
    fn removed_is_told_once_and_after_ended() {
        let (entry, mut updates) = entry("key");
        entry.mark_removed();
        assert!(updates.try_recv().is_err());
        entry.mark_ended();
        entry.mark_removed();
        let told: Vec<_> = std::iter::from_fn(|| updates.try_recv().ok()).collect();
        assert_eq!(
            told,
            vec![Update::Ended(SessionId(1)), Update::Removed(SessionId(1))]
        );
    }
}
