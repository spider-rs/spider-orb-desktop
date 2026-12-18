//! One connection's pretend browser tab: where it is, its history, and its answers.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{JPEG_BASE64, PNG_BASE64, Shared};

const TARGET: &str = "fixture-target";
const SESSION: &str = "fixture-session";
const FRAME: &str = "fixture-frame";

/// The gap between an acknowledged live picture and the next one. Short, so a test
/// sees several pictures without waiting.
const FRAME_GAP: Duration = Duration::from_millis(15);

pub(crate) struct Tab {
    history: Vec<String>,
    at: usize,
    viewport: (u64, u64),
    screencast: bool,
    frames_sent: u64,
    /// When the next live picture goes out. `None` while waiting for an
    /// acknowledgement or while the screencast is off.
    pub(crate) frame_due: Option<Instant>,
}

impl Tab {
    pub(crate) fn new() -> Self {
        Self {
            history: vec!["about:blank".to_string()],
            at: 0,
            viewport: (1280, 800),
            screencast: false,
            frames_sent: 0,
            frame_due: None,
        }
    }

    fn url(&self) -> &str {
        &self.history[self.at]
    }

    /// The next live picture as an event, if the screencast is still on.
    pub(crate) fn next_frame(&mut self, shared: &Shared) -> Option<String> {
        self.frame_due = None;
        if !self.screencast || shared.still.load(Ordering::SeqCst) {
            return None;
        }
        self.frames_sent += 1;
        Some(
            json!({
                "method": "Page.screencastFrame",
                "sessionId": SESSION,
                "params": {
                    "data": shared.picture(),
                    "sessionId": self.frames_sent,
                    "metadata": {
                        "offsetTop": 0,
                        "pageScaleFactor": 1,
                        "deviceWidth": self.viewport.0,
                        "deviceHeight": self.viewport.1,
                        "scrollOffsetX": 0,
                        "scrollOffsetY": 0,
                    },
                },
            })
            .to_string(),
        )
    }

    /// Answer one call. The first message is the reply; events follow it.
    pub(crate) fn handle(&mut self, shared: &Shared, call: &Value) -> Vec<String> {
        let id = call.get("id").cloned().unwrap_or(Value::Null);
        let method = call.get("method").and_then(Value::as_str).unwrap_or("");
        let params = call.get("params").cloned().unwrap_or(Value::Null);
        let mut events = Vec::new();

        let result = match method {
            "Target.setDiscoverTargets" => Ok(json!({})),
            "Target.createTarget" => Ok(json!({ "targetId": TARGET })),
            "Target.attachToTarget" => Ok(json!({ "sessionId": SESSION })),
            "Browser.getVersion" => Ok(json!({
                "protocolVersion": "1.3",
                "product": "Chrome/140.0.0.0",
            })),
            "Page.navigate" => {
                let url = params.get("url").and_then(Value::as_str).unwrap_or("");
                if cannot_load(url) {
                    Ok(json!({ "frameId": FRAME, "errorText": "net::ERR_NAME_NOT_RESOLVED" }))
                } else {
                    self.history.truncate(self.at + 1);
                    self.history.push(url.to_string());
                    self.at += 1;
                    self.loaded(&mut events);
                    Ok(json!({ "frameId": FRAME, "loaderId": "fixture-loader" }))
                }
            }
            "Page.getNavigationHistory" => {
                let entries: Vec<Value> = self
                    .history
                    .iter()
                    .enumerate()
                    .map(|(id, url)| json!({ "id": id, "url": url, "title": "" }))
                    .collect();
                Ok(json!({ "currentIndex": self.at, "entries": entries }))
            }
            "Page.navigateToHistoryEntry" => {
                let id = params.get("entryId").and_then(Value::as_u64);
                match id.filter(|id| (*id as usize) < self.history.len()) {
                    Some(id) => {
                        self.at = id as usize;
                        self.loaded(&mut events);
                        Ok(json!({}))
                    }
                    None => Err("No entry with passed id"),
                }
            }
            "Page.reload" => {
                self.loaded(&mut events);
                Ok(json!({}))
            }
            "Page.captureScreenshot" => {
                let jpeg = params.get("format").and_then(Value::as_str) == Some("jpeg");
                Ok(json!({ "data": if jpeg { JPEG_BASE64 } else { PNG_BASE64 } }))
            }
            "Page.startScreencast" => {
                if shared.screencast.load(Ordering::SeqCst) {
                    self.screencast = true;
                    self.frame_due = Some(Instant::now());
                    Ok(json!({}))
                } else {
                    Err("'Page.startScreencast' wasn't found")
                }
            }
            "Page.screencastFrameAck" => {
                if self.screencast {
                    self.frame_due = Some(Instant::now() + FRAME_GAP);
                }
                Ok(json!({}))
            }
            "Page.stopScreencast" => {
                self.screencast = false;
                self.frame_due = None;
                Ok(json!({}))
            }
            "Runtime.evaluate" => {
                let expression = params
                    .get("expression")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                Ok(json!({ "result": self.evaluate(shared, expression, &mut events) }))
            }
            "Input.dispatchMouseEvent" => {
                self.mouse(shared, &params, &mut events);
                Ok(json!({}))
            }
            "Emulation.setDeviceMetricsOverride" => {
                let side =
                    |name: &str, old: u64| params.get(name).and_then(Value::as_u64).unwrap_or(old);
                self.viewport = (
                    side("width", self.viewport.0),
                    side("height", self.viewport.1),
                );
                Ok(json!({}))
            }
            "Spider.scrape" => Ok(shared.page(self.url()).data),
            "Spider.getMetering" => Ok(json!({ "credits_used": shared.credits_used() })),
            _ if method.ends_with(".enable")
                || method.starts_with("Input.")
                || method.starts_with("Emulation.") =>
            {
                Ok(json!({}))
            }
            _ => Err("method not found"),
        };

        let mut reply = match result {
            Ok(result) => json!({ "id": id, "result": result }),
            Err(message) => json!({ "id": id, "error": { "code": -32601, "message": message } }),
        };
        if let Some(session) = call.get("sessionId") {
            reply["sessionId"] = session.clone();
        }
        let mut out = vec![reply.to_string()];
        out.extend(events.into_iter().map(|(method, params)| {
            json!({ "method": method, "params": params, "sessionId": SESSION }).to_string()
        }));
        out
    }

    /// The events a browser sends when a page finishes loading.
    fn loaded(&mut self, events: &mut Vec<(&'static str, Value)>) {
        events.push((
            "Page.frameNavigated",
            json!({ "frame": { "id": FRAME, "loaderId": "fixture-loader", "url": self.url() } }),
        ));
        events.push(("Page.domContentEventFired", json!({ "timestamp": 1 })));
        events.push(("Page.loadEventFired", json!({ "timestamp": 1 })));
        events.push(("Page.frameStoppedLoading", json!({ "frameId": FRAME })));
    }

    // There is no script engine here. The expressions the SDK and orb_core send are
    // few and fixed, so each is recognised by a piece of its text.
    fn evaluate(
        &mut self,
        shared: &Shared,
        expression: &str,
        events: &mut Vec<(&'static str, Value)>,
    ) -> Value {
        let page = shared.page(self.url());
        let text = |value: String| json!({ "type": "string", "value": value });
        if expression.contains("JSON.stringify([location.href") {
            return text(json!([self.url(), page.title]).to_string());
        }
        // `look.js` in orb_core.
        if expression.contains("elementFromPoint") {
            let elements: Vec<Value> = page
                .links
                .iter()
                .map(|link| {
                    json!({
                        "kind": "link",
                        "name": link.href,
                        "value": "",
                        "href": link.href,
                        "x": link.x + link.width / 2.0,
                        "y": link.y + link.height / 2.0,
                    })
                })
                .collect();
            return text(
                json!({
                    "url": self.url(),
                    "title": page.title,
                    "width": self.viewport.0,
                    "height": self.viewport.1,
                    "scroll": 0,
                    "length": self.viewport.1,
                    "elements": elements,
                    "text": format!("The text of {}", page.title),
                })
                .to_string(),
            );
        }
        if expression.contains("outerHTML") {
            return text(page.html);
        }
        if expression.contains("document.readyState") {
            return text("complete".to_string());
        }
        if expression.contains("location.reload()") {
            self.loaded(events);
            return json!({ "type": "undefined" });
        }
        if expression.contains("document.title") {
            return text(page.title);
        }
        if expression.contains("location.href") {
            return text(self.url().to_string());
        }
        json!({ "type": "undefined" })
    }

    /// A left button released inside a link loads the link's address.
    fn mouse(&mut self, shared: &Shared, params: &Value, events: &mut Vec<(&'static str, Value)>) {
        let is = |name: &str, want: &str| params.get(name).and_then(Value::as_str) == Some(want);
        let single = params.get("clickCount").and_then(Value::as_u64) == Some(1);
        if !(is("type", "mouseReleased") && is("button", "left") && single) {
            return;
        }
        let at = |name: &str| params.get(name).and_then(Value::as_f64).unwrap_or(-1.0);
        let (x, y) = (at("x"), at("y"));
        let hit = shared.page(self.url()).links.into_iter().find(|link| {
            x >= link.x && x < link.x + link.width && y >= link.y && y < link.y + link.height
        });
        if let Some(link) = hit {
            self.history.truncate(self.at + 1);
            self.history.push(link.href);
            self.at += 1;
            self.loaded(events);
        }
    }
}

fn cannot_load(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    host.ends_with(".invalid")
}
