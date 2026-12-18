//! The local HTTP API. It listens on 127.0.0.1 only and runs every call on the
//! person's own key, through `orb_core::Sessions`.
//!
//! Three things keep other programs and web pages out:
//!
//! - The listener binds 127.0.0.1. [`serve`] takes a port and no address, so there is
//!   no way to ask for anything wider.
//! - Every request must carry a bearer token that is made fresh on each start.
//! - The `Host` header must name this machine. A web page that points its own domain
//!   at 127.0.0.1 (DNS rebinding) sends its domain there and is turned away. No CORS
//!   headers are ever sent, so a browser will not let a page read an answer either.
//!
//! Routes, all under the bearer token:
//!
//! - `POST /v1/sessions` opens a session and answers once it is ready.
//! - `GET /v1/sessions` and `GET /v1/sessions/{id}` read sessions.
//! - `DELETE /v1/sessions/{id}` closes and forgets one.
//! - `POST /v1/sessions/{id}/navigate` loads `{"url": "..."}` in one.
//! - `POST /v1/scrape` loads a page in a session of its own and answers with
//!   `{"url", "html", "data"}`. `data` is filled when the body has `"extract": true`.
//! - `POST /v1/screenshot` does the same and answers with a PNG.
//! - `POST /mcp` takes a Model Context Protocol message, so an AI agent can drive
//!   sessions step by step.

mod agent;
mod mcp;
pub mod stdio;

use std::fmt;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Request as HttpRequest, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use orb_core::{OrbError, Reply, Request, SessionId, SessionOptions, SessionSnapshot, Sessions};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinSet;

/// How long one call may take from start to finish. Opening a session and loading a
/// slow page both fit well inside it.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How many connections may be open at once. More wait their turn. Any program on this
/// computer can connect, with or without the token, and each connection takes one of
/// the app's file handles, of which macOS gives an app 256.
const MAX_CONNECTIONS: usize = 32;
/// How long a connection may take to send a request's headers, and how long it may sit
/// idle between requests.
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);

/// The header of an `/mcp` answer that holds [`Running::proof`].
pub(crate) const PROOF: &str = "x-spider-orb";

/// The API while it runs. It stops when this is dropped.
pub struct Running {
    addr: SocketAddr,
    token: String,
    proof: String,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Running {
    /// Where the API listens. Always on 127.0.0.1.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The address to give a client, `http://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The token a request must send as `Authorization: Bearer TOKEN`. It is new on
    /// every start.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// What `/mcp` answers carry in [`PROOF`], so that the caller knows this is the
    /// program that made the token.
    pub fn proof(&self) -> &str {
        &self.proof
    }

    /// Stop listening and cut any call still running. Sessions those calls opened
    /// for themselves are closed.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

// Written by hand so that printing the handle can never show the token.
impl fmt::Debug for Running {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Running")
            .field("addr", &self.addr)
            .field("token", &"***")
            .finish()
    }
}

/// Start the API on 127.0.0.1 at `port`. Port 0 lets the system pick one; read it
/// back from [`Running::port`]. The API runs on a thread of its own, so the caller
/// needs no async runtime.
pub fn serve(sessions: Sessions, port: u16) -> std::io::Result<Running> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let token = new_token()?;
    let proof = new_token()?;
    let state = Arc::new(Shared {
        sessions,
        token: token.clone(),
        proof: proof.clone(),
        hosts: [
            format!("127.0.0.1:{}", addr.port()),
            format!("localhost:{}", addr.port()),
        ],
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (stop, stopped) = oneshot::channel();
    let thread = thread::Builder::new()
        .name("orb-api".into())
        .spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                // Leaving this block drops the runtime, which ends every call in
                // flight. A quitting app should not wait on a slow page.
                tokio::select! {
                    _ = accept(listener, router(state)) => {}
                    _ = stopped => {}
                }
            });
        })?;
    Ok(Running {
        addr,
        token,
        proof,
        stop: Some(stop),
        thread: Some(thread),
    })
}

/// Answer connections until dropped, which cuts every one of them.
async fn accept(listener: tokio::net::TcpListener, router: Router) {
    let free = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut open = JoinSet::new();
    loop {
        let Ok(place) = Arc::clone(&free).acquire_owned().await else {
            return;
        };
        // Forget the connections that have ended.
        while open.try_join_next().is_some() {}
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(_) => {
                // The caller hung up, or the app is out of file handles for now.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let service = TowerToHyperService::new(router.clone());
        open.spawn(async move {
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_TIMEOUT)
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(place);
        });
    }
}

/// 32 bytes from the system's random source, as 64 hex digits.
fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

struct Shared {
    sessions: Sessions,
    token: String,
    proof: String,
    /// The two `Host` values that mean this machine and this port.
    hosts: [String; 2],
}

type App = State<Arc<Shared>>;

fn router(state: Arc<Shared>) -> Router {
    Router::new()
        .route("/v1/sessions", post(open_session).get(list_sessions))
        .route("/v1/sessions/{id}", get(get_session).delete(delete_session))
        .route("/v1/sessions/{id}/navigate", post(navigate))
        .route("/v1/scrape", post(scrape))
        .route("/v1/screenshot", post(screenshot))
        .route("/mcp", post(mcp_message))
        .fallback(not_found)
        // Added last so that it also covers the fallback: a caller without the token
        // learns nothing, not even which paths exist.
        .layer(middleware::from_fn_with_state(Arc::clone(&state), guard))
        .with_state(state)
}

/// An error as the API answers it: a status and `{"error": "..."}`.
struct Failure(StatusCode, String);

impl Failure {
    fn new(status: StatusCode, text: &str) -> Self {
        Self(status, text.to_string())
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, axum::Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<OrbError> for Failure {
    fn from(error: OrbError) -> Self {
        let status = match &error {
            OrbError::NoSession(_) => StatusCode::NOT_FOUND,
            OrbError::Ended => StatusCode::GONE,
            OrbError::RateLimit | OrbError::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            OrbError::OutOfCredits => StatusCode::PAYMENT_REQUIRED,
            OrbError::Timeout => StatusCode::GATEWAY_TIMEOUT,
            // 401 here means the local token was wrong. A Spider key that Spider
            // turned down is trouble further along, so it is a 502 like the rest.
            OrbError::Auth
            | OrbError::Connection(_)
            | OrbError::Navigation(_)
            | OrbError::Other(_) => StatusCode::BAD_GATEWAY,
        };
        Failure(status, error.to_string())
    }
}

/// Turn away anything that is not this machine's own client, before any route runs.
async fn guard(State(shared): App, request: HttpRequest, next: Next) -> Response {
    let headers = request.headers();
    let host = headers.get(HOST).and_then(|value| value.to_str().ok());
    let local = host.is_some_and(|host| {
        shared
            .hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
    });
    if !local {
        return Failure::new(
            StatusCode::FORBIDDEN,
            "This API answers only when it is addressed as 127.0.0.1 or localhost.",
        )
        .into_response();
    }
    let sent = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
        });
    if !sent.is_some_and(|sent| same(sent.as_bytes(), shared.token.as_bytes())) {
        return Failure::new(
            StatusCode::UNAUTHORIZED,
            "Send the API token as: Authorization: Bearer TOKEN",
        )
        .into_response();
    }
    next.run(request).await
}

/// Compare without stopping at the first difference, so the time taken says
/// nothing about how much of a guess was right.
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

async fn not_found() -> Failure {
    Failure::new(StatusCode::NOT_FOUND, "There is nothing at this address.")
}

/// Read a JSON body. An empty body is an empty object, so `POST /v1/sessions` works
/// with no body at all.
fn body(bytes: &Bytes) -> Result<Value, Failure> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) if value.is_object() => Ok(value),
        Ok(_) => Err(Failure::new(
            StatusCode::BAD_REQUEST,
            "The body must be a JSON object.",
        )),
        Err(error) => Err(Failure(
            StatusCode::BAD_REQUEST,
            format!("The body is not valid JSON: {error}"),
        )),
    }
}

fn options(body: Value) -> Result<SessionOptions, Failure> {
    serde_json::from_value(body).map_err(|error| {
        Failure(
            StatusCode::BAD_REQUEST,
            format!("The session options are not valid: {error}"),
        )
    })
}

fn url_of(body: &Value) -> Result<String, Failure> {
    body.get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .ok_or_else(|| Failure::new(StatusCode::BAD_REQUEST, "The body needs a \"url\"."))
}

fn session_id(text: &str) -> Result<SessionId, Failure> {
    text.parse().map(SessionId).map_err(|_| {
        Failure(
            StatusCode::NOT_FOUND,
            format!("There is no session {text}."),
        )
    })
}

/// Open a session. Options that are turned away before anything is sent are the
/// caller's mistake, so they are a 400 and not trouble with Spider.
///
/// A session opened here starts with live pictures off: a program that calls the API
/// is not looking at them. The window turns them on for the session it shows.
fn open(sessions: &Sessions, options: SessionOptions) -> Result<SessionId, Failure> {
    sessions
        .open_for_program(options)
        .map_err(|error| match error {
            OrbError::Other(text) => Failure(StatusCode::BAD_REQUEST, text),
            other => other.into(),
        })
}

/// Bound a call. The futures from `Sessions` have no time limit of their own.
async fn within<T>(work: impl Future<Output = Result<T, OrbError>>) -> Result<T, Failure> {
    match tokio::time::timeout(CALL_TIMEOUT, work).await {
        Ok(result) => result.map_err(Failure::from),
        Err(_) => Err(OrbError::Timeout.into()),
    }
}

/// What went wrong when the session last loaded an address. Other trouble in the
/// session, such as a click from the window that failed, is not this call's.
fn loaded(sessions: &Sessions, id: SessionId) -> Result<(), Failure> {
    sessions
        .load_failure(id)
        .map_or(Ok(()), |error| Err(error.into()))
}

/// A session one call opens for itself. It is closed and forgotten when the call
/// ends, however it ends, so a failed or abandoned call leaves nothing running.
struct Temporary {
    sessions: Sessions,
    id: SessionId,
    kept: bool,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        self.sessions.remove(self.id);
    }
}

impl Temporary {
    fn open(sessions: &Sessions, options: SessionOptions) -> Result<Self, Failure> {
        Ok(Self {
            id: open(sessions, options)?,
            sessions: sessions.clone(),
            kept: false,
        })
    }

    /// Leave the session open after the call.
    fn keep(mut self) {
        self.kept = true;
    }

    /// Open a session on `url` with no live pictures, and wait for the page.
    async fn load(sessions: &Sessions, body: Value) -> Result<Self, Failure> {
        let url = url_of(&body)?;
        let mut options = options(body)?;
        options.url = Some(url);
        let session = Self::open(sessions, options)?;
        within(sessions.ready(session.id)).await?;
        loaded(sessions, session.id)?;
        Ok(session)
    }

    async fn request(&self, request: Request) -> Result<Reply, Failure> {
        within(self.sessions.request(self.id, request)).await
    }
}

async fn open_session(State(shared): App, bytes: Bytes) -> Result<Response, Failure> {
    let snapshot = agent::open(&shared.sessions, options(body(&bytes)?)?).await?;
    Ok((StatusCode::CREATED, axum::Json(snapshot)).into_response())
}

async fn list_sessions(State(shared): App) -> axum::Json<Vec<SessionSnapshot>> {
    axum::Json(shared.sessions.list())
}

async fn get_session(
    State(shared): App,
    Path(id): Path<String>,
) -> Result<axum::Json<SessionSnapshot>, Failure> {
    let id = session_id(&id)?;
    shared
        .sessions
        .get(id)
        .map(axum::Json)
        .ok_or_else(|| OrbError::NoSession(id).into())
}

async fn delete_session(State(shared): App, Path(id): Path<String>) -> Result<StatusCode, Failure> {
    agent::close(&shared.sessions, session_id(&id)?)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn navigate(
    State(shared): App,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Result<axum::Json<SessionSnapshot>, Failure> {
    let id = session_id(&id)?;
    let url = url_of(&body(&bytes)?)?;
    agent::navigate(&shared.sessions, id, url)
        .await
        .map(axum::Json)
}

async fn mcp_message(State(shared): App, bytes: Bytes) -> impl IntoResponse {
    (
        [(PROOF, shared.proof.clone())],
        mcp_answer(&shared, &bytes).await,
    )
}

async fn mcp_answer(shared: &Shared, bytes: &Bytes) -> Response {
    let Ok(message) = serde_json::from_slice::<Value>(bytes) else {
        let answer = mcp::failure(&Value::Null, -32700, "This is not valid JSON.");
        return (StatusCode::BAD_REQUEST, axum::Json(answer)).into_response();
    };
    match mcp::answer(Some(&shared.sessions), &message).await {
        Some(answer) => axum::Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn scrape(State(shared): App, bytes: Bytes) -> Result<axum::Json<Value>, Failure> {
    let body = body(&bytes)?;
    let extract = body
        .get("extract")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let session = Temporary::load(&shared.sessions, body).await?;
    let Reply::Html(html) = session.request(Request::Html).await? else {
        return Err(OrbError::Other("The page's HTML could not be read.".into()).into());
    };
    let data = if extract {
        match session.request(Request::Scrape).await? {
            Reply::Scrape(data) => data,
            _ => Value::Null,
        }
    } else {
        Value::Null
    };
    // After redirects the page's address can differ from the one asked for.
    let url = shared
        .sessions
        .get(session.id)
        .map(|snapshot| snapshot.url)
        .unwrap_or_default();
    Ok(axum::Json(
        json!({ "url": url, "html": html, "data": data }),
    ))
}

async fn screenshot(State(shared): App, bytes: Bytes) -> Result<Response, Failure> {
    let session = Temporary::load(&shared.sessions, body(&bytes)?).await?;
    let Reply::Screenshot(png) = session.request(Request::Screenshot).await? else {
        return Err(OrbError::Other("The screenshot could not be taken.".into()).into());
    };
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, "image/png".parse().expect("a valid header"));
    Ok((headers, png).into_response())
}
