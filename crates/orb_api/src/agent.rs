//! What a program does in a session step by step: read the page, act, read it again.
//! The HTTP routes and the MCP tools both come here.

use std::time::Duration;

use orb_core::{
    Command, OrbError, Reply, Request, SessionId, SessionOptions, SessionSnapshot, Sessions,
};
use serde::{Deserialize, Serialize};

use crate::{Failure, Temporary, loaded, within};

/// How long a page gets to start on what an action set off, before it is read. Once a
/// load has started, the service holds the reading back until the new page is there.
const REACT: Duration = Duration::from_millis(500);

/// The page as it stands, as `Request::Look` reads it.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Page {
    pub url: String,
    pub title: String,
    /// The part in view, in CSS pixels.
    pub width: f64,
    pub height: f64,
    /// How far down the page is scrolled, and how long it is.
    pub scroll: f64,
    pub length: f64,
    pub elements: Vec<Element>,
    pub text: String,
}

/// Something in view that can be clicked or typed into.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Element {
    pub kind: String,
    pub name: String,
    pub value: String,
    pub href: String,
    /// Where to click it.
    pub x: f64,
    pub y: f64,
}

/// Open a session and wait until its first page has loaded.
pub(crate) async fn open(
    sessions: &Sessions,
    options: SessionOptions,
) -> Result<SessionSnapshot, Failure> {
    // Until the caller has its answer nobody knows the session's id, so it is closed
    // if the page does not load, the caller hangs up or the API is switched off.
    let session = Temporary::open(sessions, options)?;
    let snapshot = within(sessions.ready(session.id)).await?;
    loaded(sessions, session.id)?;
    session.keep();
    Ok(snapshot)
}

/// Open a session and read its first page. The session is kept only if both work, since
/// a caller that gets an error has no number to close it by.
pub(crate) async fn open_and_read(
    sessions: &Sessions,
    options: SessionOptions,
) -> Result<(SessionId, Page), Failure> {
    let session = Temporary::open(sessions, options)?;
    within(sessions.ready(session.id)).await?;
    loaded(sessions, session.id)?;
    let page = page(sessions, session.id).await?;
    let id = session.id;
    session.keep();
    Ok((id, page))
}

pub(crate) async fn navigate(
    sessions: &Sessions,
    id: SessionId,
    url: String,
) -> Result<SessionSnapshot, Failure> {
    sessions.send(id, Command::Navigate(url));
    // Commands and requests of a session run in order, so the answer to this
    // request arrives only after the page has loaded. The HTML itself is not used.
    within(sessions.request(id, Request::Html)).await?;
    loaded(sessions, id)?;
    sessions
        .get(id)
        .ok_or_else(|| OrbError::NoSession(id).into())
}

pub(crate) async fn page(sessions: &Sessions, id: SessionId) -> Result<Page, Failure> {
    let Reply::Look(page) = within(sessions.request(id, Request::Look)).await? else {
        return Err(OrbError::Other("The page could not be read.".into()).into());
    };
    serde_json::from_value(page)
        .map_err(|_| OrbError::Other("The page could not be read.".into()).into())
}

/// A JPEG of the part of the page in view.
pub(crate) async fn picture(sessions: &Sessions, id: SessionId) -> Result<Vec<u8>, Failure> {
    match within(sessions.request(id, Request::View)).await? {
        Reply::View(jpeg) => Ok(jpeg),
        _ => Err(OrbError::Other("The picture could not be taken.".into()).into()),
    }
}

/// Run commands in order, up to the first that fails, then read the page they led to.
pub(crate) async fn act(
    sessions: &Sessions,
    id: SessionId,
    commands: Vec<Command>,
) -> Result<Page, Failure> {
    for command in commands {
        // Text must not go into another field because the click on this one failed.
        within(sessions.run(id, command)).await?;
    }
    tokio::time::sleep(REACT).await;
    page(sessions, id).await
}

pub(crate) fn close(sessions: &Sessions, id: SessionId) -> Result<(), Failure> {
    if sessions.get(id).is_none() {
        return Err(OrbError::NoSession(id).into());
    }
    sessions.remove(id);
    Ok(())
}
