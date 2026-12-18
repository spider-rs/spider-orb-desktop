//! A stand-in for the browser service, for tests. It listens on 127.0.0.1 and speaks
//! enough of the protocol for `spider-browser` to open a session against it.
//!
//! There is no browser behind it. A "page" is a title, some HTML and a few link
//! rectangles, and every picture is the same small image. What it does well is
//! remember: each call it receives is kept, so a test can check that a click or a
//! key press arrived with the right numbers.
//!
//! ```no_run
//! let fixture = orb_fixture::Fixture::start();
//! // Point the client at fixture.url() with fixture.key(), drive it, then:
//! assert!(fixture.wait_for("Page.navigate", 1, std::time::Duration::from_secs(2)));
//! ```

mod tab;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use tab::Tab;

/// The key a fixture accepts unless it was started with another.
pub const KEY: &str = "fixture-key";

/// A 16 by 10 PNG. Every screenshot is this picture.
pub const PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAKCAIAAAAy3EnLAAABIUlEQVR42g3LkbYGIRSA0fs4P8fDw/HhVhhEURC24sOtcCCKgsHW91h3tu+/n2CES7gFK4jghCAkoQhNUKELj7CEV/j7eYzn8twe6xGP8wRP8hRP86inex7P8rz+CxETuSJ3xEYk4iIhkiIl0iIa6ZEnsiJv/ELGZK7MnbEZybhMyKRMybSMZnrmyazMm79QMZWrcldsRSquEiqpUiqtopVeeSqr8tYvKEa5lFuxiihOCUpSitIUVbryKEt59QsDM7gG98AOZOAGYZAGZdAGOuiDZ7AG7/jCxEyuyT2xE5m4SZikSZm0iU765JmsyTu/sDGba3Nv7EY2bhM2aVM2baObvnk2a/PuLxzM4TrcB3uQgzuEQzqUQzvooR+ewzq8h38CJR7whtpNEAAAAABJRU5ErkJggg==";

/// A 16 by 10 JPEG. Every live picture is this one.
pub const JPEG_BASE64: &str = "/9j/4AAQSkZJRgABAQAASABIAAD/4QBMRXhpZgAATU0AKgAAAAgAAYdpAAQAAAABAAAAGgAAAAAAA6ABAAMAAAABAAEAAKACAAQAAAABAAAAEKADAAQAAAABAAAACgAAAAD/7QA4UGhvdG9zaG9wIDMuMAA4QklNBAQAAAAAAAA4QklNBCUAAAAAABDUHYzZjwCyBOmACZjs+EJ+/8AAEQgACgAQAwEiAAIRAQMRAf/EAB8AAAEFAQEBAQEBAAAAAAAAAAABAgMEBQYHCAkKC//EALUQAAIBAwMCBAMFBQQEAAABfQECAwAEEQUSITFBBhNRYQcicRQygZGhCCNCscEVUtHwJDNicoIJChYXGBkaJSYnKCkqNDU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6g4SFhoeIiYqSk5SVlpeYmZqio6Slpqeoqaqys7S1tre4ubrCw8TFxsfIycrS09TV1tfY2drh4uPk5ebn6Onq8fLz9PX29/j5+v/EAB8BAAMBAQEBAQEBAQEAAAAAAAABAgMEBQYHCAkKC//EALURAAIBAgQEAwQHBQQEAAECdwABAgMRBAUhMQYSQVEHYXETIjKBCBRCkaGxwQkjM1LwFWJy0QoWJDThJfEXGBkaJicoKSo1Njc4OTpDREVGR0hJSlNUVVZXWFlaY2RlZmdoaWpzdHV2d3h5eoKDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uLj5OXm5+jp6vLz9PX29/j5+v/bAEMABAQEBAQEBgQEBgkGBgYJDAkJCQkMDwwMDAwMDxIPDw8PDw8SEhISEhISEhUVFRUVFRkZGRkZHBwcHBwcHBwcHP/bAEMBBAUFBwcHDAcHDB0UEBQdHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHf/dAAQAAf/aAAwDAQACEQMRAD8Aq2Ph/p8tdhY+H+ny1t2KrxwK7CxVeOBX22MzGrqfFcN5tW90/9k=";

/// The bytes of [`PNG_BASE64`].
pub fn png() -> Vec<u8> {
    decode(PNG_BASE64)
}

/// The bytes of [`JPEG_BASE64`].
pub fn jpeg() -> Vec<u8> {
    decode(JPEG_BASE64)
}

fn decode(text: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .expect("the built-in pictures are valid base64")
}

/// A page the fixture can "load".
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub title: String,
    pub html: String,
    /// What a scrape of this page returns.
    pub data: Value,
    /// Rectangles that load another address when clicked.
    pub links: Vec<Link>,
}

impl Page {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_string(),
            html: format!(
                "<html><head><title>{title}</title></head><body><h1>{title}</h1></body></html>"
            ),
            data: json!({ "title": title }),
            links: Vec::new(),
        }
    }

    pub fn html(mut self, html: &str) -> Self {
        self.html = html.to_string();
        self
    }

    pub fn data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    /// A click inside this rectangle loads `href`.
    pub fn link(mut self, x: f64, y: f64, width: f64, height: f64, href: &str) -> Self {
        self.links.push(Link {
            x,
            y,
            width,
            height,
            href: href.to_string(),
        });
        self
    }
}

/// A clickable rectangle on a [`Page`], in CSS pixels.
#[derive(Clone, Debug)]
pub struct Link {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub href: String,
}

/// One call the fixture received.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub method: String,
    pub params: Value,
}

#[derive(Clone)]
enum Control {
    Drop,
    Close(u16, String),
    Emit(String),
}

pub(crate) struct Shared {
    key: String,
    pages: Mutex<HashMap<String, Page>>,
    calls: Mutex<Vec<Call>>,
    connections: Mutex<Vec<HashMap<String, String>>>,
    control: broadcast::Sender<Control>,
    sockets: AtomicUsize,
    stalled: AtomicBool,
    silent: Mutex<Vec<String>>,
    pub(crate) still: AtomicBool,
    pub(crate) screencast: AtomicBool,
    reject_status: AtomicU16,
    close_bad_keys: AtomicBool,
    credits_used: Mutex<f64>,
    /// A JPEG to send as the live picture in place of the built-in one, as base64.
    picture: Mutex<Option<String>>,
}

// A test that panics while it holds one of these locks should not hide its own
// message behind a poisoned lock in the next call.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shared {
    pub(crate) fn page(&self, url: &str) -> Page {
        if let Some(page) = lock(&self.pages).get(url) {
            return page.clone();
        }
        Page::new(&format!("Page at {url}"))
    }

    fn is_silent(&self, call: &Value) -> bool {
        let method = call.get("method").and_then(Value::as_str).unwrap_or("");
        self.stalled.load(Ordering::SeqCst) || lock(&self.silent).iter().any(|name| name == method)
    }

    pub(crate) fn credits_used(&self) -> f64 {
        *lock(&self.credits_used)
    }

    /// The live picture as base64: the one a test set, else the built-in JPEG.
    pub(crate) fn picture(&self) -> String {
        lock(&self.picture)
            .clone()
            .unwrap_or_else(|| JPEG_BASE64.to_string())
    }
}

/// A running fixture. It stops when dropped.
pub struct Fixture {
    addr: SocketAddr,
    shared: Arc<Shared>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    /// Start a fixture that accepts [`KEY`].
    pub fn start() -> Self {
        Self::start_with_key(KEY)
    }

    /// Start a fixture on its own thread, so it serves tests on any executor or none.
    pub fn start_with_key(key: &str) -> Self {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind 127.0.0.1");
        listener
            .set_nonblocking(true)
            .expect("a nonblocking listener");
        let addr = listener.local_addr().expect("a local address");
        let (control, _) = broadcast::channel(64);
        let shared = Arc::new(Shared {
            key: key.to_string(),
            pages: Mutex::new(HashMap::new()),
            calls: Mutex::new(Vec::new()),
            connections: Mutex::new(Vec::new()),
            control,
            sockets: AtomicUsize::new(0),
            stalled: AtomicBool::new(false),
            silent: Mutex::new(Vec::new()),
            still: AtomicBool::new(false),
            screencast: AtomicBool::new(true),
            reject_status: AtomicU16::new(0),
            close_bad_keys: AtomicBool::new(false),
            credits_used: Mutex::new(0.0),
            picture: Mutex::new(None),
        });
        let (shutdown, stopped) = oneshot::channel();
        let for_thread = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("orb-fixture".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("a runtime");
                runtime.block_on(async move {
                    let listener = TcpListener::from_std(listener).expect("a tokio listener");
                    tokio::select! {
                        _ = accept(listener, for_thread) => {}
                        _ = stopped => {}
                    }
                });
            })
            .expect("a thread");
        Self {
            addr,
            shared,
            shutdown: Some(shutdown),
            thread: Some(thread),
        }
    }

    /// The address to give the client as its server, `ws://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!("ws://{}", self.addr)
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The key this fixture accepts.
    pub fn key(&self) -> &str {
        &self.shared.key
    }

    /// Say what loads at an address. Any other address loads a page named after it,
    /// and a host that ends in `.invalid` does not load at all.
    pub fn page(&self, url: &str, page: Page) {
        lock(&self.shared.pages).insert(url.to_string(), page);
    }

    /// Every call received so far, oldest first.
    pub fn calls(&self) -> Vec<Call> {
        lock(&self.shared.calls).clone()
    }

    /// The params of every call to one method, oldest first.
    pub fn calls_to(&self, method: &str) -> Vec<Value> {
        lock(&self.shared.calls)
            .iter()
            .filter(|call| call.method == method)
            .map(|call| call.params.clone())
            .collect()
    }

    /// Forget the calls received so far.
    pub fn clear_calls(&self) {
        lock(&self.shared.calls).clear();
    }

    /// Wait until `method` has been called at least `count` times. False when the
    /// time runs out first. This blocks the calling thread, which is what a test
    /// wants: the client under test runs on threads of its own.
    pub fn wait_for(&self, method: &str, count: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.calls_to(method).len() >= count {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The query of every connection attempt, oldest first, wrong keys included.
    pub fn connections(&self) -> Vec<HashMap<String, String>> {
        lock(&self.shared.connections).clone()
    }

    /// How many sockets are open now.
    pub fn open_sockets(&self) -> usize {
        self.shared.sockets.load(Ordering::SeqCst)
    }

    /// Drop every open socket with no closing handshake, as a lost network does.
    pub fn drop_sockets(&self) {
        let _ = self.shared.control.send(Control::Drop);
    }

    /// Close every open socket with a close code and reason.
    pub fn close_sockets(&self, code: u16, reason: &str) {
        let _ = self
            .shared
            .control
            .send(Control::Close(code, reason.to_string()));
    }

    /// While stalled the fixture records calls and answers none of them.
    pub fn stall(&self, stalled: bool) {
        self.shared.stalled.store(stalled, Ordering::SeqCst);
    }

    /// Record calls to these methods and answer none of them, until told otherwise.
    /// Everything else works as before.
    pub fn leave_unanswered(&self, methods: &[&str]) {
        *lock(&self.shared.silent) = methods.iter().map(|name| name.to_string()).collect();
    }

    /// While still, the screencast sends nothing, as when a browser misses a change.
    pub fn hold_screencast(&self, still: bool) {
        self.shared.still.store(still, Ordering::SeqCst);
    }

    /// Send an event to every open socket, such as `Spider.captchaDetected`.
    pub fn emit(&self, method: &str, params: Value) {
        let text = json!({ "method": method, "params": params }).to_string();
        let _ = self.shared.control.send(Control::Emit(text));
    }

    /// Whether `Page.startScreencast` works. When it does not, a client has to fall
    /// back to screenshots.
    pub fn set_screencast(&self, supported: bool) {
        self.shared.screencast.store(supported, Ordering::SeqCst);
    }

    /// Refuse every new connection with this HTTP status, whatever its key. `None`
    /// goes back to checking the key.
    pub fn reject_with(&self, status: Option<u16>) {
        self.shared
            .reject_status
            .store(status.unwrap_or(0), Ordering::SeqCst);
    }

    /// Answer a wrong key by accepting the socket and closing it with code 4001,
    /// in place of an HTTP 401.
    pub fn close_wrong_keys(&self, on: bool) {
        self.shared.close_bad_keys.store(on, Ordering::SeqCst);
    }

    /// Send this JPEG as every live picture from now on, in place of the small
    /// built-in one. For a caller that wants to look at what a client draws.
    pub fn set_picture(&self, jpeg: &[u8]) {
        use base64::Engine;
        let text = base64::engine::general_purpose::STANDARD.encode(jpeg);
        *lock(&self.shared.picture) = Some(text);
    }

    /// What `Spider.getMetering` reports from now on.
    pub fn set_credits_used(&self, credits: f64) {
        *lock(&self.shared.credits_used) = credits;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(serve(stream, Arc::clone(&shared)));
    }
}

enum Verdict {
    Accept,
    WrongKey,
}

async fn serve(stream: TcpStream, shared: Arc<Shared>) {
    // Subscribe before the handshake so a drop sent right after it is not missed.
    let mut control = shared.control.subscribe();
    let mut verdict = Verdict::Accept;
    let check = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let refuse = |status: StatusCode, text: &str| {
            let mut refusal = ErrorResponse::new(Some(text.to_string()));
            *refusal.status_mut() = status;
            refusal
        };
        if request.uri().path() != "/v1/browser" {
            return Err(refuse(StatusCode::NOT_FOUND, "not found"));
        }
        let query: HashMap<String, String> =
            url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
                .into_owned()
                .collect();
        let key_matches = query.get("token").is_some_and(|token| *token == shared.key);
        lock(&shared.connections).push(query);
        let forced = shared.reject_status.load(Ordering::SeqCst);
        if forced != 0 {
            let status = StatusCode::from_u16(forced).unwrap_or(StatusCode::BAD_GATEWAY);
            return Err(refuse(status, "refused"));
        }
        if !key_matches {
            if shared.close_bad_keys.load(Ordering::SeqCst) {
                verdict = Verdict::WrongKey;
                return Ok(response);
            }
            return Err(refuse(StatusCode::UNAUTHORIZED, "invalid token"));
        }
        Ok(response)
    };
    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, check).await else {
        return;
    };
    if matches!(verdict, Verdict::WrongKey) {
        let _ = socket.close(Some(close_frame(4001, "invalid token"))).await;
        return;
    }

    shared.sockets.fetch_add(1, Ordering::SeqCst);
    let mut tab = Tab::new();
    loop {
        let frame_due = tab.frame_due;
        tokio::select! {
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let replies = match serde_json::from_str::<Value>(&text) {
                        Ok(call) => {
                            record(&shared, &call);
                            if shared.is_silent(&call) {
                                Vec::new()
                            } else {
                                tab.handle(&shared, &call)
                            }
                        }
                        Err(_) => Vec::new(),
                    };
                    let mut failed = false;
                    for reply in replies {
                        failed |= socket.send(Message::Text(reply)).await.is_err();
                    }
                    if failed {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            order = control.recv() => match order {
                Ok(Control::Drop) => break,
                Ok(Control::Close(code, reason)) => {
                    let _ = socket.close(Some(close_frame(code, &reason))).await;
                    break;
                }
                Ok(Control::Emit(text)) => {
                    if socket.send(Message::Text(text)).await.is_err() {
                        break;
                    }
                }
                Err(_) => {}
            },
            _ = wait_until(frame_due), if frame_due.is_some() => {
                if let Some(frame) = tab.next_frame(&shared)
                    && socket.send(Message::Text(frame)).await.is_err()
                {
                    break;
                }
            }
        }
    }
    shared.sockets.fetch_sub(1, Ordering::SeqCst);
}

async fn wait_until(when: Option<Instant>) {
    if let Some(when) = when {
        tokio::time::sleep_until(when.into()).await;
    }
}

fn close_frame(code: u16, reason: &str) -> CloseFrame<'static> {
    CloseFrame {
        code: CloseCode::from(code),
        reason: reason.to_string().into(),
    }
}

fn record(shared: &Shared, call: &Value) {
    let Some(method) = call.get("method").and_then(Value::as_str) else {
        return;
    };
    lock(&shared.calls).push(Call {
        method: method.to_string(),
        params: call.get("params").cloned().unwrap_or(Value::Null),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Error;

    async fn call(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<TcpStream>,
        >,
        message: Value,
    ) -> Value {
        let id = message["id"].clone();
        socket
            .send(Message::Text(message.to_string()))
            .await
            .unwrap();
        loop {
            let Some(Ok(Message::Text(text))) = socket.next().await else {
                panic!("the socket ended before an answer");
            };
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["id"] == id {
                return value;
            }
        }
    }

    #[tokio::test]
    async fn a_wrong_key_is_refused_with_401() {
        let fixture = Fixture::start();
        let url = format!("{}/v1/browser?token=wrong", fixture.url());
        match connect_async(&url).await {
            Err(Error::Http(response)) => assert_eq!(response.status(), 401),
            other => panic!("expected an HTTP refusal, got {:?}", other.map(|_| ())),
        }
        assert_eq!(fixture.connections()[0]["token"], "wrong");
        assert_eq!(fixture.open_sockets(), 0);
    }

    #[tokio::test]
    async fn another_path_is_not_found() {
        let fixture = Fixture::start();
        let url = format!("{}/v2/browser?token={KEY}", fixture.url());
        match connect_async(&url).await {
            Err(Error::Http(response)) => assert_eq!(response.status(), 404),
            other => panic!("expected an HTTP refusal, got {:?}", other.map(|_| ())),
        }
    }

    #[tokio::test]
    async fn it_attaches_loads_and_records() {
        let fixture = Fixture::start();
        fixture.page("https://example.com/", Page::new("Example"));
        let url = format!("{}/v1/browser?token={KEY}&mode=cua", fixture.url());
        let (mut socket, _) = connect_async(&url).await.unwrap();
        assert_eq!(fixture.connections()[0]["mode"], "cua");

        let made = call(
            &mut socket,
            json!({"id": 1, "method": "Target.createTarget", "params": {"url": "about:blank"}}),
        )
        .await;
        let target = made["result"]["targetId"].as_str().unwrap().to_string();
        let attached = call(
            &mut socket,
            json!({"id": 2, "method": "Target.attachToTarget", "params": {"targetId": target, "flatten": true}}),
        )
        .await;
        let session = attached["result"]["sessionId"]
            .as_str()
            .unwrap()
            .to_string();

        let loaded = call(
            &mut socket,
            json!({"id": 3, "method": "Page.navigate", "sessionId": session, "params": {"url": "https://example.com/"}}),
        )
        .await;
        assert!(loaded["result"]["errorText"].is_null());
        let title = call(
            &mut socket,
            json!({"id": 4, "method": "Runtime.evaluate", "sessionId": session, "params": {"expression": "document.title", "returnByValue": true}}),
        )
        .await;
        assert_eq!(title["result"]["result"]["value"], "Example");

        let shot = call(
            &mut socket,
            json!({"id": 5, "method": "Page.captureScreenshot", "sessionId": session, "params": {"format": "png"}}),
        )
        .await;
        assert_eq!(shot["result"]["data"], PNG_BASE64);

        assert_eq!(
            fixture.calls_to("Page.navigate"),
            vec![json!({"url": "https://example.com/"})]
        );
        assert_eq!(fixture.open_sockets(), 1);

        fixture.drop_sockets();
        // The socket ends without a closing handshake.
        while let Some(Ok(_)) = socket.next().await {}
    }

    #[tokio::test]
    async fn a_stalled_fixture_records_and_stays_quiet() {
        let fixture = Fixture::start();
        let url = format!("{}/v1/browser?token={KEY}", fixture.url());
        let (mut socket, _) = connect_async(&url).await.unwrap();
        fixture.stall(true);
        socket
            .send(Message::Text(
                json!({"id": 1, "method": "Target.createTarget", "params": {}}).to_string(),
            ))
            .await
            .unwrap();
        assert!(fixture.wait_for("Target.createTarget", 1, Duration::from_secs(2)));
        let quiet = tokio::time::timeout(Duration::from_millis(100), socket.next()).await;
        assert!(quiet.is_err(), "a stalled fixture answered");
    }
}
