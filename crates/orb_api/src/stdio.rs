//! MCP for an agent that starts this program itself: one message a line on stdin, one
//! answer a line on stdout.
//!
//! When the app's window is open with its local API on, the calls go there, so the
//! person can watch. Otherwise the sessions run here, with no window.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::net::Ipv4Addr;
use std::thread;
use std::time::Duration;

use axum::body::Body;
use hyper::Request;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use hyper_util::rt::TokioIo;
use orb_core::Sessions;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::mcp;

/// How long the window has to answer that it is there.
const PROBE: Duration = Duration::from_secs(2);
/// A little longer than the window's own limit on one call, so its word comes first.
const FORWARD: Duration = Duration::from_secs(130);
/// The most one answer from the window may hold. A picture of a page is the largest.
const MOST: usize = 64 << 20;

/// The window's local API.
#[derive(Clone)]
pub struct Window {
    pub port: u16,
    pub token: String,
}

/// Where a call runs.
#[derive(Clone)]
enum Host {
    Here(Sessions),
    Window(Window),
}

/// A finished call: the answer, and the sessions it opened or closed in the window.
struct Done {
    answer: Option<Value>,
    opened: Option<u64>,
    closed: Option<u64>,
    window: Option<Window>,
}

/// Serve until stdin ends. `here` starts sessions in this process and is called only
/// when the window is not there. `window` says how to reach the window, if it is on.
pub fn run(
    here: impl Fn() -> Result<Sessions, String>,
    window: impl Fn() -> Option<Window>,
) -> std::io::Result<()> {
    let (lines, incoming) = mpsc::unbounded_channel();
    thread::Builder::new()
        .name("orb-stdin".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if lines.send(line).is_err() {
                    break;
                }
            }
        })?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(incoming, here, window, say))
}

async fn serve(
    mut lines: mpsc::UnboundedReceiver<String>,
    here: impl Fn() -> Result<Sessions, String>,
    window: impl Fn() -> Option<Window>,
    mut out: impl FnMut(&Value) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut own: Option<Sessions> = None;
    let mut known: Option<Window> = None;
    // Sessions this agent opened in the window and has not closed.
    let mut left_open = HashSet::new();
    let mut last_window = None;
    let mut running = JoinSet::new();
    let mut more = true;
    while more || !running.is_empty() {
        tokio::select! {
            line = lines.recv(), if more => {
                let Some(line) = line else {
                    more = false;
                    continue;
                };
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    out(&mcp::failure(&Value::Null, -32700, "This is not valid JSON."))?;
                    continue;
                };
                if message.get("method").and_then(Value::as_str) != Some("tools/call") {
                    if let Some(answer) = mcp::answer(None, &message).await {
                        out(&answer)?;
                    }
                    continue;
                }
                // An agent with sessions here stays here, or it would lose them.
                let settled = own.as_ref().filter(|own| !own.list().is_empty()).cloned();
                let host = match settled {
                    Some(own) => Ok(Host::Here(own)),
                    None => match reach(&mut known, &window).await {
                        Some(window) => Ok(Host::Window(window)),
                        None => match &own {
                            Some(own) => Ok(Host::Here(own.clone())),
                            None => here().map(|new| Host::Here(own.insert(new).clone())),
                        },
                    },
                };
                match host {
                    Ok(host) => {
                        running.spawn(run_one(host, message));
                    }
                    Err(why) => {
                        let id = message.get("id").cloned().unwrap_or(Value::Null);
                        out(&mcp::trouble(&id, &why))?;
                    }
                }
            }
            Some(done) = running.join_next(), if !running.is_empty() => {
                let Ok(done) = done else { continue };
                if let Some(id) = done.opened {
                    left_open.insert(id);
                }
                if let Some(id) = done.closed {
                    left_open.remove(&id);
                }
                last_window = done.window.or(last_window);
                if let Some(answer) = done.answer {
                    out(&answer)?;
                }
            }
        }
    }
    // The agent has gone, and an open session goes on using credits.
    if let Some(window) = last_window {
        for id in left_open {
            let _ = post(&window, &close_call(id)).await;
        }
    }
    Ok(())
}

fn close_call(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "tools/call",
        "params": { "name": "close_session", "arguments": { "session": id } },
    })
}

/// Write one answer on a line of its own.
fn say(answer: &Value) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{answer}")?;
    out.flush()
}

/// The window, if it answers. What worked last is tried before asking again, because
/// asking reads the keychain.
async fn reach(known: &mut Option<Window>, ask: &impl Fn() -> Option<Window>) -> Option<Window> {
    let ping = json!({ "jsonrpc": "2.0", "id": 0, "method": "ping" });
    if let Some(window) = known.as_ref()
        && matches!(timeout(PROBE, post(window, &ping)).await, Ok(Ok(_)))
    {
        return known.clone();
    }
    *known = ask();
    let window = known.as_ref()?;
    match timeout(PROBE, post(window, &ping)).await {
        Ok(Ok(_)) => known.clone(),
        _ => {
            *known = None;
            None
        }
    }
}

async fn run_one(host: Host, message: Value) -> Done {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let window = match host {
        Host::Here(sessions) => {
            return Done {
                answer: mcp::answer(Some(&sessions), &message).await,
                opened: None,
                closed: None,
                window: None,
            };
        }
        Host::Window(window) => window,
    };
    let params = &message["params"];
    let answer = match timeout(FORWARD, post(&window, &message)).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(_)) => Some(mcp::trouble(
            &id,
            "The Spider Orb window stopped answering.",
        )),
        Err(_) => Some(mcp::trouble(&id, "The browser took too long to answer.")),
    };
    let worked = answer
        .as_ref()
        .is_some_and(|answer| answer["result"].is_object() && answer["result"]["isError"] != true);
    let is = |name: &str| worked && params["name"] == name;
    let opened = is("open_session")
        .then(|| answer.as_ref()?["result"]["structuredContent"]["session"].as_u64())
        .flatten();
    let closed = is("close_session")
        .then(|| params["arguments"]["session"].as_u64())
        .flatten();
    Done {
        answer,
        opened,
        closed,
        window: Some(window),
    }
}

/// Send one message to the window's `/mcp`. `None` when it needed no answer.
async fn post(window: &Window, message: &Value) -> Result<Option<Value>, String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, window.port))
        .await
        .map_err(|error| text(&error))?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|error| text(&error))?;
    let connection = tokio::spawn(connection);
    let request = Request::post("/mcp")
        .header(HOST, format!("127.0.0.1:{}", window.port))
        .header(AUTHORIZATION, format!("Bearer {}", window.token))
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(message.to_string()))
        .map_err(|error| text(&error))?;
    let result = async {
        let response = sender
            .send_request(request)
            .await
            .map_err(|error| text(&error))?;
        let status = response.status();
        let body = axum::body::to_bytes(Body::new(response.into_body()), MOST)
            .await
            .map_err(|error| text(&error))?;
        if !status.is_success() {
            return Err(format!("the window answered {status}"));
        }
        if body.is_empty() {
            return Ok(None);
        }
        serde_json::from_slice(&body)
            .map(Some)
            .map_err(|error| text(&error))
    }
    .await;
    connection.abort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use orb_core::Config;
    use orb_fixture::{Fixture, Page};

    fn sessions(fixture: &Fixture) -> Sessions {
        let mut config = Config::new(fixture.key());
        config.server_url = Some(fixture.url());
        Sessions::new(config).unwrap()
    }

    fn call(id: u64, name: &str, arguments: Value) -> String {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        })
        .to_string()
    }

    /// Send each line once the one before it has its answer, then hang up.
    async fn talk(
        script: Vec<String>,
        here: impl Fn() -> Result<Sessions, String>,
        window: impl Fn() -> Option<Window>,
    ) -> Vec<Value> {
        let (lines, incoming) = mpsc::unbounded_channel();
        let mut script = script.into_iter();
        let mut next = script.next();
        let mut lines = Some(lines);
        let mut send = move || {
            match next.take() {
                Some(line) => {
                    let _ = lines.as_ref().unwrap().send(line);
                    next = script.next();
                }
                None => lines = None,
            };
        };
        send();
        let mut answers = Vec::new();
        serve(incoming, here, window, |answer| {
            answers.push(answer.clone());
            send();
            Ok(())
        })
        .await
        .unwrap();
        answers
    }

    #[tokio::test]
    async fn calls_go_to_an_open_window_and_what_they_opened_is_closed_at_the_end() {
        let fixture = Fixture::start();
        fixture.page("https://example.com/", Page::new("Example"));
        let shown = sessions(&fixture);
        let api = crate::serve(shown.clone(), 0).unwrap();
        let mine = shown.open(Default::default()).unwrap();
        let window = Window {
            port: api.port(),
            token: api.token().to_string(),
        };
        let answers = talk(
            vec![
                call(1, "open_session", json!({ "url": "https://example.com/" })),
                call(2, "list_sessions", json!({})),
            ],
            || panic!("the window is there"),
            || Some(window.clone()),
        )
        .await;
        let text = answers[0]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Title: Example"), "{text}");
        // The person's own session is listed too, and is left open.
        let text = answers[1]["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        let left: Vec<_> = shown.list().into_iter().map(|session| session.id).collect();
        assert_eq!(left, [mine]);
    }

    #[tokio::test]
    async fn without_a_window_the_sessions_run_here() {
        let fixture = Fixture::start();
        let own = sessions(&fixture);
        // A window that has closed leaves word of a port nobody answers on.
        let gone = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let answers = talk(
            vec![
                "not json".into(),
                call(1, "open_session", json!({})),
                call(2, "close_session", json!({ "session": 1 })),
            ],
            || Ok(own.clone()),
            || {
                Some(Window {
                    port: gone,
                    token: "old".into(),
                })
            },
        )
        .await;
        assert_eq!(answers[0]["error"]["code"], -32700);
        assert_eq!(answers[1]["result"]["structuredContent"]["session"], 1);
        assert_eq!(answers[2]["id"], 2);
        assert!(own.list().is_empty());
    }

    #[tokio::test]
    async fn with_no_key_the_agent_is_told_so() {
        let answers = talk(
            vec![call(7, "open_session", json!({}))],
            || Err("There is no key.".into()),
            || None,
        )
        .await;
        assert_eq!(answers[0]["id"], 7);
        assert_eq!(answers[0]["result"]["isError"], true);
        assert_eq!(
            answers[0]["result"]["content"][0]["text"],
            "There is no key."
        );
    }
}
