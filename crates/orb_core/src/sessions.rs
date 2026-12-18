//! The handle the window and the local API hold.
//!
//! The signatures in this file are the contract between the crates. Change a body
//! freely; change a signature only together with every caller.

use std::future::Future;
use std::sync::Arc;

use crate::{
    Command, Config, Frame, LogEntry, OrbError, Reply, Request, SessionId, SessionOptions,
    SessionSnapshot, Update,
};

/// Every open session, and the runtime they run on. Clones share the same sessions.
#[derive(Clone)]
pub struct Sessions {
    _config: Arc<Config>,
}

impl Sessions {
    /// Start the runtime thread. No network is touched until a session is opened.
    pub fn new(config: Config) -> std::io::Result<Self> {
        Ok(Self {
            _config: Arc::new(config),
        })
    }

    /// Open a session. Returns at once with the session in `Connecting`; the socket
    /// comes up in the background and an [`Update::Changed`] follows.
    pub fn open(&self, _options: SessionOptions) -> Result<SessionId, OrbError> {
        todo!()
    }

    /// Every session that has not been removed, oldest first.
    pub fn list(&self) -> Vec<SessionSnapshot> {
        todo!()
    }

    pub fn get(&self, _id: SessionId) -> Option<SessionSnapshot> {
        todo!()
    }

    /// The session's log, oldest first. It keeps the newest 500 lines.
    pub fn log(&self, _id: SessionId) -> Vec<LogEntry> {
        todo!()
    }

    /// The newest live picture, if one has arrived.
    pub fn frame(&self, _id: SessionId) -> Option<Arc<Frame>> {
        todo!()
    }

    /// Queue a command and return. Commands of one session run in the order sent.
    pub fn send(&self, _id: SessionId, _command: Command) {
        todo!()
    }

    /// Read something from a session. The future runs on this crate's runtime and can
    /// be awaited anywhere.
    pub fn request(
        &self,
        _id: SessionId,
        _request: Request,
    ) -> impl Future<Output = Result<Reply, OrbError>> + Send + 'static {
        async { todo!() }
    }

    /// Wait until a session is `Ready` or has failed. The local API uses this to
    /// answer `POST /v1/sessions` with a live session.
    pub fn ready(
        &self,
        _id: SessionId,
    ) -> impl Future<Output = Result<SessionSnapshot, OrbError>> + Send + 'static {
        async { todo!() }
    }

    /// Forget an ended session. An open one is closed first.
    pub fn remove(&self, _id: SessionId) {
        todo!()
    }

    /// Close every session. Called when the app quits; returns once the sockets are
    /// told to close, without waiting for the service.
    pub fn close_all(&self) {
        todo!()
    }

    /// A stream of what changes from now on.
    pub fn subscribe(&self) -> Updates {
        todo!()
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
