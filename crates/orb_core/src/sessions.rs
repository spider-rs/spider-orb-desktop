//! The handle the window and the local API hold.
//!
//! The signatures in this file are the contract between the crates. Change a body
//! freely; change a signature only together with every caller.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use dashmap::DashMap;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};

use crate::actor::{self, Slot};
use crate::entry::{Entry, Hub, Msg};
use crate::{
    Command, Config, Frame, LogEntry, OrbError, Reply, Request, SessionId, SessionOptions,
    SessionSnapshot, SessionState, Update,
};

/// Every open session, and the runtime they run on. Clones share the same sessions.
#[derive(Clone)]
pub struct Sessions {
    inner: Arc<Inner>,
}

struct Inner {
    config: Arc<Config>,
    /// `None` only while dropping.
    runtime: Option<Runtime>,
    sessions: DashMap<SessionId, Arc<Entry>>,
    last_id: AtomicU64,
    /// Sessions that have not ended. Counted apart from the map, which also holds
    /// ended sessions until they are removed.
    open: Arc<AtomicUsize>,
    hub: Arc<Hub>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for session in self.sessions.iter() {
            session.shut();
        }
        self.hub.close();
        // A plain drop of a runtime blocks, and panics inside another runtime's
        // task. The last clone can be dropped anywhere, so this must not.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Sessions {
    /// Start the runtime thread. No network is touched until a session is opened.
    pub fn new(config: Config) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("orb-sessions")
            .enable_all()
            .build()?;
        Ok(Self {
            inner: Arc::new(Inner {
                config: Arc::new(config),
                runtime: Some(runtime),
                sessions: DashMap::new(),
                last_id: AtomicU64::new(0),
                open: Arc::new(AtomicUsize::new(0)),
                hub: Arc::new(Hub::new()),
            }),
        })
    }

    fn entry(&self, id: SessionId) -> Option<Arc<Entry>> {
        self.inner
            .sessions
            .get(&id)
            .map(|entry| Arc::clone(entry.value()))
    }

    /// Open a session. Returns at once with the session in `Connecting`; the socket
    /// comes up in the background and an [`Update::Changed`] follows.
    pub fn open(&self, options: SessionOptions) -> Result<SessionId, OrbError> {
        self.start(options, false)
    }

    /// Open a session for a program. It starts with live pictures off, because nobody
    /// may be looking, and the window leaves the page's size alone, because the program
    /// clicks at positions it read earlier.
    pub fn open_for_program(&self, options: SessionOptions) -> Result<SessionId, OrbError> {
        self.start(options, true)
    }

    /// Whether [`Sessions::open_for_program`] opened this session.
    pub fn is_by_program(&self, id: SessionId) -> bool {
        self.entry(id)
            .is_some_and(|entry| entry.by_program.load(Ordering::Acquire))
    }

    fn start(&self, mut options: SessionOptions, by_program: bool) -> Result<SessionId, OrbError> {
        let inner = &self.inner;
        options.stealth = options.stealth.min(3);
        options.country = match options.country.as_deref().map(str::trim) {
            None | Some("") => None,
            // The country goes into the connection's address as it is, so anything
            // but two letters is turned away here.
            Some(code) if code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) => {
                Some(code.to_ascii_uppercase())
            }
            Some(_) => {
                return Err(OrbError::Other(
                    "A country is a two-letter code, such as US.".into(),
                ));
            }
        };

        let most = inner.config.max_sessions;
        inner
            .open
            .try_update(Ordering::AcqRel, Ordering::Acquire, |open| {
                (open < most).then_some(open + 1)
            })
            .map_err(|_| OrbError::TooMany(most))?;
        let slot = Slot(Arc::clone(&inner.open));

        let id = SessionId(inner.last_id.fetch_add(1, Ordering::AcqRel) + 1);
        let (queue, waiting) = mpsc::unbounded_channel();
        let entry = Arc::new(Entry::new(
            id,
            options,
            queue,
            Arc::clone(&inner.hub),
            &inner.config.api_key,
        ));
        if by_program {
            entry.by_program.store(true, Ordering::Release);
            // Queued before anyone hears of the session, so that a window which shows it
            // and turns its pictures on comes second.
            let _ = entry.queue.send(Msg::Command(Command::SetLive(false)));
        }
        inner.sessions.insert(id, Arc::clone(&entry));
        inner.hub.emit(Update::Opened(id));
        if let Some(runtime) = &inner.runtime {
            runtime.spawn(actor::run(entry, Arc::clone(&inner.config), waiting, slot));
        }
        Ok(id)
    }

    /// Every session that has not been removed, oldest first.
    pub fn list(&self) -> Vec<SessionSnapshot> {
        let mut all: Vec<_> = self
            .inner
            .sessions
            .iter()
            .map(|entry| entry.snapshot())
            .collect();
        all.sort_by_key(|snapshot| snapshot.id);
        all
    }

    pub fn get(&self, id: SessionId) -> Option<SessionSnapshot> {
        self.entry(id).map(|entry| entry.snapshot())
    }

    /// The session's log, oldest first. It keeps the newest 500 lines.
    pub fn log(&self, id: SessionId) -> Vec<LogEntry> {
        self.entry(id)
            .map(|entry| entry.log_lines())
            .unwrap_or_default()
    }

    /// The newest live picture, if one has arrived.
    pub fn frame(&self, id: SessionId) -> Option<Arc<Frame>> {
        self.entry(id).and_then(|entry| entry.frame())
    }

    /// Why the last address sent to a session did not load, or `None` when it did.
    pub fn load_failure(&self, id: SessionId) -> Option<OrbError> {
        self.entry(id)
            .and_then(|entry| entry.load_failure.load_full())
            .map(|error| OrbError::clone(&error))
    }

    /// Queue a command and return. Commands of one session start in the order sent, but
    /// input does not wait for a page load, and a new load takes the place of one that
    /// is still running. `Stop` and `Close` wait for nothing that is slow.
    pub fn send(&self, id: SessionId, command: Command) {
        if let Some(entry) = self.entry(id) {
            if command == Command::Close
                && matches!(
                    entry.state(),
                    SessionState::Connecting | SessionState::Loading
                )
            {
                return entry.shut();
            }
            // The queue is closed once the session has ended, and a command for an
            // ended session has nowhere to go.
            let _ = entry.queue.send(Msg::Command(command));
        }
    }

    /// Queue a command like [`Sessions::send`] and wait for how it went. To close a
    /// session use [`Sessions::remove`] or send `Close`, which end it with no answer.
    pub fn run(
        &self,
        id: SessionId,
        command: Command,
    ) -> impl Future<Output = Result<(), OrbError>> + Send + 'static {
        let (reply, answer) = oneshot::channel();
        let queued = self
            .entry(id)
            .map(|entry| entry.queue.send(Msg::Run(command, reply)).is_ok());
        async move {
            match queued {
                None => Err(OrbError::NoSession(id)),
                Some(false) => Err(OrbError::Ended),
                Some(true) => answer.await.unwrap_or(Err(OrbError::Ended)),
            }
        }
    }

    /// Read something from a session, once every command sent before this has run and
    /// the page has loaded. The future runs on this crate's runtime and can
    /// be awaited anywhere.
    pub fn request(
        &self,
        id: SessionId,
        request: Request,
    ) -> impl Future<Output = Result<Reply, OrbError>> + Send + 'static {
        // Queued here, not in the future, so a request keeps its place among the
        // commands sent around it even if the future is polled late.
        let (reply, answer) = oneshot::channel();
        let queued = self
            .entry(id)
            .map(|entry| entry.queue.send(Msg::Request(request, reply)).is_ok());
        async move {
            match queued {
                None => Err(OrbError::NoSession(id)),
                Some(false) => Err(OrbError::Ended),
                // The sender is dropped unanswered when the session ends first.
                Some(true) => answer.await.unwrap_or(Err(OrbError::Ended)),
            }
        }
    }

    /// Wait until a session is `Ready` or has failed. The local API uses this to
    /// answer `POST /v1/sessions` with a live session.
    pub fn ready(
        &self,
        id: SessionId,
    ) -> impl Future<Output = Result<SessionSnapshot, OrbError>> + Send + 'static {
        let entry = self.entry(id);
        async move {
            let entry = entry.ok_or(OrbError::NoSession(id))?;
            let mut changed = entry.watch();
            loop {
                let snapshot = entry.snapshot();
                match &snapshot.state {
                    SessionState::Ready => return Ok(snapshot),
                    SessionState::Closed => return Err(OrbError::Ended),
                    SessionState::Failed(text) => {
                        return Err(match entry.failure.load_full() {
                            Some(error) => OrbError::clone(&error),
                            None => OrbError::Other(text.clone()),
                        });
                    }
                    SessionState::Connecting | SessionState::Loading => {}
                }
                if changed.changed().await.is_err() {
                    return Err(OrbError::Ended);
                }
            }
        }
    }

    /// Forget an ended session. An open one is closed first.
    pub fn remove(&self, id: SessionId) {
        if let Some((_, entry)) = self.inner.sessions.remove(&id) {
            entry.shut();
            entry.mark_removed();
        }
    }

    /// Close every session. Called when the app quits; returns once the sockets are
    /// told to close, without waiting for the service.
    pub fn close_all(&self) {
        for entry in self.inner.sessions.iter() {
            entry.shut();
        }
    }

    /// A stream of what changes from now on.
    pub fn subscribe(&self) -> Updates {
        Updates {
            rx: self.inner.hub.subscribe(),
        }
    }
}

/// What [`Sessions::subscribe`] returns.
pub struct Updates {
    pub(crate) rx: tokio::sync::mpsc::UnboundedReceiver<Update>,
}

impl Updates {
    /// The next change. `None` once every [`Sessions`] clone is gone.
    pub async fn next(&mut self) -> Option<Update> {
        self.rx.recv().await
    }

    /// A change that is already waiting, without waiting for one.
    pub fn try_next(&mut self) -> Option<Update> {
        self.rx.try_recv().ok()
    }
}
