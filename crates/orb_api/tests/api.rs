//! Every route of the local API, over a real socket, against `orb_fixture`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use orb_api::Running;
use orb_core::{Config, SessionOptions, SessionState, Sessions};
use orb_fixture::{Fixture, Page};
use serde_json::{Value, json};

struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&self.body)))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn error(&self) -> String {
        self.json()["error"]
            .as_str()
            .expect("an error text")
            .to_string()
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One request, written by hand so that a test can send any `Host` it likes.
struct Call<'a> {
    method: &'a str,
    path: &'a str,
    host: Option<String>,
    token: Option<String>,
    body: Option<Value>,
    extra: Vec<(&'a str, &'a str)>,
}

struct Rig {
    fixture: Fixture,
    sessions: Sessions,
    api: Running,
}

impl Rig {
    fn new() -> Self {
        let fixture = Fixture::start();
        fixture.page(
            "https://example.com/item",
            Page::new("Item")
                .html("<html><body><p>one item</p></body></html>")
                .data(json!({"name": "Item"})),
        );
        let mut config = Config::new(fixture.key());
        config.server_url = Some(fixture.url());
        config.max_sessions = 2;
        let sessions = Sessions::new(config).unwrap();
        let api = orb_api::serve(sessions.clone(), 0).unwrap();
        Self {
            fixture,
            sessions,
            api,
        }
    }

    fn call<'a>(&self, method: &'a str, path: &'a str) -> Call<'a> {
        Call {
            method,
            path,
            host: Some(format!("127.0.0.1:{}", self.api.port())),
            token: Some(self.api.token().to_string()),
            body: None,
            extra: Vec::new(),
        }
    }

    /// Send a request and hand back the open connection without reading the answer.
    fn begin(&self, call: Call<'_>) -> TcpStream {
        let mut request = format!("{} {} HTTP/1.1\r\n", call.method, call.path);
        if let Some(host) = &call.host {
            request += &format!("Host: {host}\r\n");
        }
        if let Some(token) = &call.token {
            request += &format!("Authorization: Bearer {token}\r\n");
        }
        for (name, value) in &call.extra {
            request += &format!("{name}: {value}\r\n");
        }
        let body = call.body.map(|body| body.to_string()).unwrap_or_default();
        if !body.is_empty() {
            request += "Content-Type: application/json\r\n";
        }
        request += &format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );

        let mut stream = TcpStream::connect(self.api.addr()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream
    }

    fn send(&self, call: Call<'_>) -> Answer {
        let mut stream = self.begin(call);
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();

        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("a complete response");
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let mut lines = head.lines();
        let status = lines
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .and_then(|code| code.parse().ok())
            .expect("a status line");
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
            .collect();
        Answer {
            status,
            headers,
            body: raw[split + 4..].to_vec(),
        }
    }

    fn get(&self, path: &str) -> Answer {
        self.send(self.call("GET", path))
    }

    fn post(&self, path: &str, body: Value) -> Answer {
        let mut call = self.call("POST", path);
        call.body = Some(body);
        self.send(call)
    }

    fn delete(&self, path: &str) -> Answer {
        self.send(self.call("DELETE", path))
    }
}

#[test]
fn it_listens_on_loopback_with_a_fresh_token() {
    let rig = Rig::new();
    assert!(rig.api.addr().ip().is_loopback());
    assert_eq!(
        rig.api.url(),
        format!("http://127.0.0.1:{}", rig.api.port())
    );
    let token = rig.api.token();
    assert_eq!(token.len(), 64);
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(!format!("{:?}", rig.api).contains(token));

    let other = orb_api::serve(rig.sessions.clone(), 0).unwrap();
    assert_ne!(other.token(), token);
}

#[test]
fn a_missing_or_wrong_token_is_401_on_every_route() {
    let rig = Rig::new();
    let routes = [
        ("GET", "/v1/sessions"),
        ("POST", "/v1/sessions"),
        ("GET", "/v1/sessions/1"),
        ("DELETE", "/v1/sessions/1"),
        ("POST", "/v1/sessions/1/navigate"),
        ("POST", "/v1/scrape"),
        ("POST", "/v1/screenshot"),
        ("POST", "/mcp"),
        ("GET", "/nothing/here"),
        ("OPTIONS", "/v1/sessions"),
    ];
    for (method, path) in routes {
        let mut missing = rig.call(method, path);
        missing.token = None;
        let answer = rig.send(missing);
        assert_eq!(answer.status, 401, "{method} {path} without a token");
        assert!(answer.error().contains("Bearer"));

        let mut wrong = rig.call(method, path);
        wrong.token = Some("0".repeat(64));
        assert_eq!(
            rig.send(wrong).status,
            401,
            "{method} {path} with a wrong token"
        );
    }

    // The token must be sent as a bearer token and nothing else.
    let mut basic = rig.call("GET", "/v1/sessions");
    basic.token = None;
    let header = format!("Basic {}", rig.api.token());
    basic.extra.push(("Authorization", &header));
    assert_eq!(rig.send(basic).status, 401);

    // Nothing was opened by any of it.
    assert!(rig.sessions.list().is_empty());
    assert!(rig.fixture.connections().is_empty());
}

#[test]
fn a_host_that_is_not_this_machine_is_refused() {
    let rig = Rig::new();
    let port = rig.api.port();
    for host in [
        Some("evil.example".to_string()),
        Some(format!("evil.example:{port}")),
        Some("127.0.0.1".to_string()),
        Some(format!("127.0.0.1:{}", port.wrapping_add(1))),
        Some(format!("127.0.0.1.evil.example:{port}")),
        None,
    ] {
        let mut call = rig.call("GET", "/v1/sessions");
        call.host = host.clone();
        let answer = rig.send(call);
        // With no Host at all the HTTP layer itself may refuse first.
        assert!(
            matches!(answer.status, 400 | 403),
            "Host {host:?} got {}",
            answer.status
        );
    }

    for host in [format!("localhost:{port}"), format!("LOCALHOST:{port}")] {
        let mut call = rig.call("GET", "/v1/sessions");
        call.host = Some(host);
        assert_eq!(rig.send(call).status, 200);
    }
}

#[test]
fn no_answer_carries_cors_headers() {
    let rig = Rig::new();
    let mut calls = vec![rig.call("GET", "/v1/sessions")];
    let mut preflight = rig.call("OPTIONS", "/v1/sessions");
    preflight.token = None;
    preflight.extra = vec![
        ("Origin", "https://evil.example"),
        ("Access-Control-Request-Method", "POST"),
        ("Access-Control-Request-Headers", "authorization"),
    ];
    calls.push(preflight);
    let mut from_a_page = rig.call("GET", "/v1/sessions");
    from_a_page.extra = vec![("Origin", "https://evil.example")];
    calls.push(from_a_page);

    for call in calls {
        let answer = rig.send(call);
        for (name, _) in &answer.headers {
            assert!(
                !name.to_ascii_lowercase().starts_with("access-control-"),
                "sent {name}"
            );
        }
    }
}

#[test]
fn sessions_can_be_opened_read_moved_and_closed() {
    let rig = Rig::new();
    assert_eq!(rig.get("/v1/sessions").json(), json!([]));

    // No body at all opens a blank session with the defaults.
    let opened = rig.send(rig.call("POST", "/v1/sessions"));
    assert_eq!(opened.status, 201);
    let session = opened.json();
    assert_eq!(session["state"], "ready");
    assert_eq!(session["url"], "");
    let id = session["id"].as_u64().unwrap();

    let listed = rig.get("/v1/sessions").json();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], id);

    let one = rig.get(&format!("/v1/sessions/{id}"));
    assert_eq!(one.status, 200);
    assert_eq!(one.json()["id"], id);
    assert_eq!(one.header("content-type"), Some("application/json"));
    // A time is one number, and a session opened by a program takes no pictures.
    assert!(one.json()["opened_at"].as_u64().unwrap() > 1_700_000_000);
    assert_eq!(one.json()["live"], false);

    let moved = rig.post(
        &format!("/v1/sessions/{id}/navigate"),
        json!({"url": "example.com/item"}),
    );
    assert_eq!(moved.status, 200);
    assert_eq!(moved.json()["url"], "https://example.com/item");
    assert_eq!(moved.json()["title"], "Item");

    let failed = rig.post(
        &format!("/v1/sessions/{id}/navigate"),
        json!({"url": "nowhere.invalid"}),
    );
    assert_eq!(failed.status, 502);
    assert!(failed.error().contains("did not load"));

    let no_url = rig.post(&format!("/v1/sessions/{id}/navigate"), json!({}));
    assert_eq!(no_url.status, 400);

    let closed = rig.delete(&format!("/v1/sessions/{id}"));
    assert_eq!(closed.status, 204);
    assert!(closed.body.is_empty());
    assert_eq!(rig.get(&format!("/v1/sessions/{id}")).status, 404);
    assert_eq!(rig.delete(&format!("/v1/sessions/{id}")).status, 404);
    assert_eq!(rig.get("/v1/sessions").json(), json!([]));
}

#[test]
fn a_session_opens_with_the_options_in_the_body() {
    let rig = Rig::new();
    let opened = rig.post(
        "/v1/sessions",
        json!({
            "url": "https://example.com/item",
            "browser": "chrome",
            "stealth": 1,
            "country": "gb",
            "captcha": "detect",
            "viewport": [1024, 768],
        }),
    );
    assert_eq!(opened.status, 201);
    let session = opened.json();
    assert_eq!(session["title"], "Item");
    assert_eq!(session["browser"], "chrome");
    assert_eq!(session["options"]["viewport"], json!([1024, 768]));

    let query = &rig.fixture.connections()[0];
    assert_eq!(query["browser"], "chrome");
    assert_eq!(query["s"], "1");
    assert_eq!(query["country"], "GB");
    assert_eq!(query["ai_captcha"], "detect");
}

#[test]
fn bad_input_is_a_400_and_unknown_things_are_404() {
    let rig = Rig::new();
    let mut broken = rig.call("POST", "/v1/sessions");
    broken.body = Some(json!("{not json"));
    // Sent as a JSON string, which is valid JSON and not an object.
    assert_eq!(rig.send(broken).status, 400);
    assert_eq!(
        rig.post("/v1/sessions", json!({"browser": "netscape"}))
            .status,
        400
    );
    assert_eq!(
        rig.post("/v1/sessions", json!({"country": "nowhere"}))
            .status,
        400
    );
    assert_eq!(rig.post("/v1/scrape", json!({})).status, 400);
    assert_eq!(rig.post("/v1/screenshot", json!({"url": "  "})).status, 400);

    for path in ["/v1/sessions/77", "/v1/sessions/abc", "/v1/nothing", "/"] {
        let answer = rig.get(path);
        assert_eq!(answer.status, 404, "{path}");
        assert!(!answer.error().is_empty());
    }
    let nobody = rig.post("/v1/sessions/77/navigate", json!({"url": "example.com"}));
    assert_eq!(nobody.status, 404);
    assert!(rig.sessions.list().is_empty());
}

#[test]
fn too_many_sessions_is_a_429() {
    let rig = Rig::new();
    assert_eq!(rig.post("/v1/sessions", json!({})).status, 201);
    assert_eq!(rig.post("/v1/sessions", json!({})).status, 201);
    let third = rig.post("/v1/sessions", json!({}));
    assert_eq!(third.status, 429);
    assert!(third.error().contains("2 sessions are open"));
    // The one-shot routes need a session too.
    assert_eq!(
        rig.post("/v1/scrape", json!({"url": "example.com/item"}))
            .status,
        429
    );
}

#[test]
fn scrape_returns_the_page_and_leaves_nothing_open() {
    let rig = Rig::new();
    let plain = rig.post("/v1/scrape", json!({"url": "example.com/item"}));
    assert_eq!(plain.status, 200);
    assert_eq!(
        plain.json(),
        json!({
            "url": "https://example.com/item",
            "html": "<html><body><p>one item</p></body></html>",
            "data": null,
        })
    );
    assert!(rig.fixture.calls_to("Spider.scrape").is_empty());

    let extracted = rig.post(
        "/v1/scrape",
        json!({"url": "https://example.com/item", "extract": true, "country": "us"}),
    );
    assert_eq!(extracted.status, 200);
    assert_eq!(extracted.json()["data"], json!({"name": "Item"}));
    assert_eq!(rig.fixture.connections()[1]["country"], "US");

    // One-shot sessions take no pictures and are gone afterwards.
    assert!(rig.fixture.calls_to("Page.startScreencast").is_empty());
    assert!(rig.sessions.list().is_empty());

    let failed = rig.post("/v1/scrape", json!({"url": "nowhere.invalid"}));
    assert_eq!(failed.status, 502);
    assert!(failed.error().contains("did not load"));
    assert!(rig.sessions.list().is_empty());
}

#[test]
fn screenshot_returns_a_png() {
    let rig = Rig::new();
    let shot = rig.post("/v1/screenshot", json!({"url": "example.com/item"}));
    assert_eq!(shot.status, 200);
    assert_eq!(shot.header("content-type"), Some("image/png"));
    assert_eq!(shot.body, orb_fixture::png());
    assert!(shot.body.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(rig.sessions.list().is_empty());
}

#[test]
fn trouble_reaching_spider_is_a_502() {
    let fixture = Fixture::start();
    let mut config = Config::new("not-the-key");
    config.server_url = Some(fixture.url());
    let sessions = Sessions::new(config).unwrap();
    let rig = Rig {
        api: orb_api::serve(sessions.clone(), 0).unwrap(),
        fixture,
        sessions,
    };

    let refused = rig.post("/v1/sessions", json!({}));
    assert_eq!(refused.status, 502);
    assert!(refused.error().contains("did not accept this API key"));
    assert!(rig.sessions.list().is_empty());

    let scrape = rig.post("/v1/scrape", json!({"url": "example.com"}));
    assert_eq!(scrape.status, 502);

    rig.fixture.reject_with(Some(402));
    assert_eq!(rig.post("/v1/sessions", json!({})).status, 402);
    rig.fixture.reject_with(Some(429));
    assert_eq!(rig.post("/v1/sessions", json!({})).status, 429);
}

#[test]
fn a_session_that_ended_is_gone() {
    let rig = Rig::new();
    let id = rig.post("/v1/sessions", json!({})).json()["id"]
        .as_u64()
        .unwrap();
    rig.fixture.drop_sockets();
    let session = orb_core::SessionId(id);
    while !matches!(
        rig.sessions.get(session).unwrap().state,
        SessionState::Failed(_)
    ) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // It can still be read, with the reason it failed.
    let read = rig.get(&format!("/v1/sessions/{id}")).json();
    assert_eq!(read["state"], "failed");
    assert!(
        read["reason"]
            .as_str()
            .unwrap()
            .contains("Could not reach Spider")
    );
    let moved = rig.post(
        &format!("/v1/sessions/{id}/navigate"),
        json!({"url": "example.com"}),
    );
    assert_eq!(moved.status, 410);
}

#[test]
fn a_caller_that_hangs_up_leaves_no_session_open() {
    let rig = Rig::new();
    rig.fixture.stall(true);
    let mut call = rig.call("POST", "/v1/sessions");
    call.body = Some(json!({"url": "https://example.com/item"}));
    let stream = rig.begin(call);
    until("the session", || rig.sessions.list().len() == 1);
    drop(stream);
    until("the session to go", || rig.sessions.list().is_empty());
    until("its socket to close", || rig.fixture.open_sockets() == 0);
}

#[test]
fn switching_the_api_off_closes_a_session_still_opening() {
    let rig = Rig::new();
    rig.fixture.stall(true);
    let _stream = rig.begin(rig.call("POST", "/v1/sessions"));
    until("the session", || rig.sessions.list().len() == 1);
    let Rig { api, sessions, .. } = rig;
    api.shutdown();
    assert!(sessions.list().is_empty());
}

#[test]
fn a_page_that_does_not_load_is_an_error_and_other_trouble_is_not() {
    let rig = Rig::new();
    let lost = rig.post("/v1/sessions", json!({"url": "nowhere.invalid"}));
    assert_eq!(lost.status, 502);
    assert!(lost.error().contains("ERR_NAME_NOT_RESOLVED"));
    assert!(rig.sessions.list().is_empty());

    let opened = rig.post("/v1/sessions", json!({})).json();
    let path = format!("/v1/sessions/{}/navigate", opened["id"]);
    assert_eq!(
        rig.post(&path, json!({"url": "nowhere.invalid"})).status,
        502
    );
    // The earlier failure is in the log and has nothing to do with this call.
    assert_eq!(
        rig.post(&path, json!({"url": "https://example.com/item"}))
            .status,
        200
    );
}

#[test]
fn shutdown_stops_the_listener() {
    let rig = Rig::new();
    let addr = rig.api.addr();
    assert_eq!(rig.get("/v1/sessions").status, 200);
    let Rig { api, sessions, .. } = rig;
    api.shutdown();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err());
    // The sessions outlive the API.
    assert!(sessions.open(SessionOptions::default()).is_ok());
}

/// Send one MCP message and hand back its result.
fn mcp(rig: &Rig, method: &str, params: Value) -> Value {
    let answer = rig.post(
        "/mcp",
        json!({ "jsonrpc": "2.0", "id": 5, "method": method, "params": params }),
    );
    assert_eq!(answer.status, 200);
    assert_eq!(answer.json()["id"], 5);
    answer.json()
}

fn tool(rig: &Rig, name: &str, arguments: Value) -> Value {
    let answer = mcp(
        rig,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    );
    answer["result"].clone()
}

fn text(result: &Value) -> &str {
    assert_ne!(result["isError"], true, "{result}");
    result["content"][0]["text"].as_str().unwrap()
}

#[test]
fn mcp_is_behind_the_same_guards() {
    let rig = Rig::new();
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let mut page = rig.call("POST", "/mcp");
    page.host = Some("evil.example:80".into());
    page.body = Some(ping.clone());
    assert_eq!(rig.send(page).status, 403);
    let mut wrong = rig.call("POST", "/mcp");
    wrong.token = Some("0".repeat(64));
    wrong.body = Some(ping.clone());
    assert_eq!(rig.send(wrong).status, 401);

    let mut origin = rig.call("POST", "/mcp");
    origin.extra = vec![("Origin", "https://evil.example")];
    origin.body = Some(ping);
    let answer = rig.send(origin);
    assert_eq!(answer.status, 200);
    assert!(answer.header("access-control-allow-origin").is_none());
    // This server starts no stream of its own, and says so as the protocol asks.
    assert_eq!(rig.get("/mcp").status, 405);
}

#[test]
fn mcp_says_hello_and_lists_its_tools() {
    let rig = Rig::new();
    let hello = mcp(
        &rig,
        "initialize",
        json!({ "protocolVersion": "2025-03-26" }),
    );
    assert_eq!(hello["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(hello["result"]["serverInfo"]["name"], "spider-orb");
    let newer = mcp(
        &rig,
        "initialize",
        json!({ "protocolVersion": "2099-01-01" }),
    );
    assert_eq!(newer["result"]["protocolVersion"], "2025-06-18");

    let note = rig.post(
        "/mcp",
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    );
    assert_eq!(note.status, 202);
    assert!(note.body.is_empty());

    let tools = mcp(&rig, "tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 11);
    assert_eq!(mcp(&rig, "nothing", json!({}))["error"]["code"], -32601);
}

#[test]
fn an_agent_opens_reads_acts_and_closes() {
    let rig = Rig::new();
    rig.fixture.page(
        "https://example.com/",
        Page::new("Home").link(100.0, 40.0, 60.0, 20.0, "https://example.com/item"),
    );
    let opened = tool(&rig, "open_session", json!({ "url": "example.com/" }));
    let opened = text(&opened);
    assert!(opened.contains("Session 1 is open."), "{opened}");
    assert!(
        opened.contains("at 130,50, goes to https://example.com/item"),
        "{opened}"
    );
    assert!(opened.contains("The text of Home"), "{opened}");

    // The click lands on the link, and the answer is the page it led to.
    let clicked = tool(&rig, "click", json!({ "session": 1, "x": 130, "y": 50 }));
    assert!(text(&clicked).contains("Title: Item"));
    let back = tool(&rig, "go_back", json!({ "session": 1 }));
    assert!(text(&back).contains("Title: Home"));
    let first = tool(&rig, "go_back", json!({ "session": 1 }));
    assert_eq!(first["isError"], true);
    assert_eq!(
        first["content"][0]["text"],
        "There is no page to go back to."
    );

    tool(
        &rig,
        "type_text",
        json!({ "session": 1, "text": "shoes", "x": 5, "y": 6, "enter": true }),
    );
    assert_eq!(rig.fixture.calls_to("Input.insertText")[0]["text"], "shoes");
    assert_eq!(
        rig.fixture.calls_to("Input.dispatchKeyEvent")[0]["key"],
        "Enter"
    );
    tool(&rig, "scroll", json!({ "session": 1, "dy": 400 }));
    let wheel = rig.fixture.calls_to("Input.dispatchMouseEvent");
    assert_eq!(wheel.last().unwrap()["deltaY"], 400.0);

    let picture = tool(&rig, "screenshot", json!({ "session": 1 }));
    assert_eq!(picture["content"][0]["mimeType"], "image/jpeg");
    assert_eq!(picture["content"][0]["data"], orb_fixture::JPEG_BASE64);

    assert!(text(&tool(&rig, "list_sessions", json!({}))).contains("Session 1, ready: Home"));
    tool(&rig, "close_session", json!({ "session": 1 }));
    assert!(rig.sessions.list().is_empty());
}

#[test]
fn an_agent_is_told_what_went_wrong() {
    let rig = Rig::new();
    let lost = tool(&rig, "open_session", json!({ "url": "nowhere.invalid" }));
    assert_eq!(lost["isError"], true);
    assert!(
        lost["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("did not load")
    );
    assert!(rig.sessions.list().is_empty());

    let nobody = tool(&rig, "click", json!({ "session": 9, "x": 1, "y": 1 }));
    assert_eq!(nobody["content"][0]["text"], "There is no session 9.");
    for (name, arguments) in [
        ("click", json!({ "session": 1, "x": "left", "y": 1 })),
        ("read_page", json!({})),
        ("press_key", json!({ "session": 1, "key": "Control+A" })),
        ("fly", json!({})),
    ] {
        let answer = mcp(
            &rig,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        assert_eq!(answer["error"]["code"], -32602, "{name}");
    }
}
