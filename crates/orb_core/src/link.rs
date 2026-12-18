//! One protocol session with the remote browser, CDP or BiDi.
//!
//! The SDK's `ProtocolAdapter` does the same job, but its `init` takes `&mut self`
//! and waits for answers that only `route_message(&self)` can deliver, so nothing
//! can feed it while it attaches. The two sessions underneath it are public and
//! take `&self` throughout, so this wraps them directly.

use std::sync::Arc;

use serde_json::{Value, json};
use spider_browser::Result;
use spider_browser::SpiderError;
use spider_browser::protocol::bidi_session::BiDiSession;
use spider_browser::protocol::cdp_session::CDPSession;
use spider_browser::protocol::types::get_key_params;
use tokio::sync::mpsc;

pub(crate) enum Link {
    Cdp(CDPSession),
    Bidi(BiDiSession),
}

impl Link {
    /// Firefox speaks BiDi. Every other browser the service runs speaks CDP.
    pub(crate) fn new(browser: &str, out: mpsc::UnboundedSender<String>, timeout_ms: u64) -> Self {
        if browser == "firefox" {
            Link::Bidi(BiDiSession::new(out, timeout_ms))
        } else {
            Link::Cdp(CDPSession::new(out, timeout_ms))
        }
    }

    pub(crate) fn is_cdp(&self) -> bool {
        matches!(self, Link::Cdp(_))
    }

    /// Hand over a message that came in on the socket.
    pub(crate) fn handle_message(&self, text: &str) {
        match self {
            Link::Cdp(cdp) => cdp.handle_message(text),
            Link::Bidi(bidi) => bidi.handle_message(text),
        };
    }

    /// Open a page to work in.
    pub(crate) async fn attach(&self) -> Result<()> {
        match self {
            Link::Cdp(cdp) => cdp.attach_to_page().await.map(drop),
            Link::Bidi(bidi) => bidi.get_or_create_context().await.map(drop),
        }
    }

    /// Hear a protocol event. Never use this for `Page.loadEventFired`,
    /// `Page.frameStoppedLoading` or `Page.domContentEventFired`: the SDK's own
    /// navigation removes every listener on those names when it finishes.
    pub(crate) fn on(&self, method: &str, handler: Arc<dyn Fn(Value) + Send + Sync>) {
        match self {
            Link::Cdp(cdp) => cdp.on(method, handler),
            Link::Bidi(bidi) => bidi.on(method, handler),
        }
    }

    /// Send a page-scoped CDP command and return its result.
    pub(crate) async fn command(&self, method: &str, params: Value) -> Result<Value> {
        match self {
            Link::Cdp(cdp) => {
                let reply = cdp.send_to_target(method, params).await?;
                Ok(reply.get("result").cloned().unwrap_or(Value::Null))
            }
            Link::Bidi(_) => Err(SpiderError::Protocol(format!(
                "{method} is not available in this browser"
            ))),
        }
    }

    /// The name the browser gives itself, such as `Chrome/140.0.0.0`.
    pub(crate) async fn product(&self) -> Option<String> {
        let Link::Cdp(cdp) = self else {
            return None;
        };
        let reply = cdp.send("Browser.getVersion", json!({})).await.ok()?;
        Some(reply.get("result")?.get("product")?.as_str()?.to_string())
    }

    pub(crate) async fn navigate(&self, url: &str) -> Result<()> {
        match self {
            Link::Cdp(cdp) => cdp.navigate(url).await,
            Link::Bidi(bidi) => bidi.navigate(url).await,
        }
    }

    pub(crate) async fn reload(&self) -> Result<()> {
        match self {
            Link::Cdp(_) => self.command("Page.reload", json!({})).await.map(drop),
            Link::Bidi(bidi) => bidi.evaluate("window.location.reload()").await.map(drop),
        }
    }

    pub(crate) async fn evaluate(&self, expression: &str) -> Result<Value> {
        match self {
            Link::Cdp(cdp) => cdp.evaluate(expression).await,
            Link::Bidi(bidi) => bidi.evaluate(expression).await,
        }
    }

    pub(crate) async fn html(&self) -> Result<String> {
        match self {
            Link::Cdp(cdp) => cdp.get_html().await,
            Link::Bidi(bidi) => bidi.get_html().await,
        }
    }

    /// A PNG of the page, base64 encoded.
    pub(crate) async fn screenshot(&self) -> Result<String> {
        match self {
            Link::Cdp(cdp) => cdp.capture_screenshot().await,
            Link::Bidi(bidi) => bidi.capture_screenshot().await,
        }
    }

    /// A picture for the live view, base64 encoded. A JPEG where the browser can
    /// make one, since it is a fraction of a PNG's size.
    pub(crate) async fn live_picture(&self) -> Result<String> {
        match self {
            Link::Cdp(_) => {
                let result = self
                    .command(
                        "Page.captureScreenshot",
                        json!({ "format": "jpeg", "quality": 70 }),
                    )
                    .await?;
                result
                    .get("data")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| SpiderError::Protocol("the screenshot came back empty".into()))
            }
            Link::Bidi(bidi) => bidi.capture_screenshot().await,
        }
    }

    pub(crate) async fn click(&self, x: f64, y: f64) -> Result<()> {
        match self {
            Link::Cdp(cdp) => cdp.click_point(x, y).await,
            Link::Bidi(bidi) => bidi.click_point(x, y).await,
        }
    }

    /// The second click of a double click. The SDK's own double click sends both, and
    /// the page has already had the first one.
    pub(crate) async fn second_click(&self, x: f64, y: f64) -> Result<()> {
        match self {
            Link::Cdp(_) => {
                for kind in ["mousePressed", "mouseReleased"] {
                    self.command(
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": kind,
                            "x": x,
                            "y": y,
                            "button": "left",
                            "clickCount": 2,
                        }),
                    )
                    .await?;
                }
                Ok(())
            }
            // This browser counts clicks by itself, from their time and place.
            Link::Bidi(bidi) => bidi.click_point(x, y).await,
        }
    }

    pub(crate) async fn hover(&self, x: f64, y: f64) -> Result<()> {
        match self {
            Link::Cdp(cdp) => cdp.hover_point(x, y).await,
            Link::Bidi(bidi) => {
                bidi.perform_actions(pointer(vec![pointer_move(x, y)]))
                    .await
            }
        }
    }

    pub(crate) async fn insert_text(&self, text: &str) -> Result<()> {
        match self {
            Link::Cdp(cdp) => cdp.insert_text(text).await,
            Link::Bidi(bidi) => bidi.insert_text(text).await,
        }
    }

    /// Press and release one key, named as the DOM names it.
    pub(crate) async fn press_key(&self, name: &str) -> Result<()> {
        match self {
            Link::Cdp(_) => {
                let (key, code, key_code) = get_key_params(name);
                let key_code = if key_code == 0 {
                    letter_key_code(key)
                } else {
                    key_code
                };
                // The SDK's own key press sends the key's name as its text, which
                // would type the word "Enter" into a field. Only keys that produce
                // a character carry text here.
                let text = key_text(key);
                let mut down = json!({
                    "type": if text.is_some() { "keyDown" } else { "rawKeyDown" },
                    "key": key,
                    "code": code,
                    "windowsVirtualKeyCode": key_code,
                });
                if let Some(text) = text {
                    down["text"] = json!(text);
                }
                self.command("Input.dispatchKeyEvent", down).await?;
                self.command(
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyUp",
                        "key": key,
                        "code": code,
                        "windowsVirtualKeyCode": key_code,
                    }),
                )
                .await
                .map(drop)
            }
            Link::Bidi(bidi) => {
                let value = webdriver_key(name);
                bidi.perform_actions(json!([{
                    "type": "key",
                    "id": "keyboard",
                    "actions": [
                        {"type": "keyDown", "value": value},
                        {"type": "keyUp", "value": value},
                    ],
                }]))
                .await
            }
        }
    }

    /// Turn the wheel by `dx`, `dy` CSS pixels with the pointer at `x`, `y`.
    pub(crate) async fn scroll(&self, x: f64, y: f64, dx: f64, dy: f64) -> Result<()> {
        match self {
            Link::Cdp(_) => self
                .command(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mouseWheel",
                        "x": x,
                        "y": y,
                        "deltaX": dx,
                        "deltaY": dy,
                    }),
                )
                .await
                .map(drop),
            Link::Bidi(bidi) => bidi
                .evaluate(&format!("window.scrollBy({dx}, {dy})"))
                .await
                .map(drop),
        }
    }

    pub(crate) async fn set_viewport(&self, width: u32, height: u32) -> Result<()> {
        match self {
            Link::Cdp(cdp) => cdp.set_viewport(width, height, 1.0, false).await,
            Link::Bidi(bidi) => bidi
                .send(
                    "browsingContext.setViewport",
                    json!({
                        "context": bidi.context(),
                        "viewport": { "width": width, "height": height },
                    }),
                )
                .await
                .map(drop),
        }
    }

    pub(crate) fn destroy(&self) {
        match self {
            Link::Cdp(cdp) => cdp.destroy(),
            Link::Bidi(bidi) => bidi.destroy(),
        }
    }
}

fn pointer_move(x: f64, y: f64) -> Value {
    json!({"type": "pointerMove", "x": x.round() as i64, "y": y.round() as i64})
}

fn pointer(actions: Vec<Value>) -> Value {
    json!([{"type": "pointer", "id": "mouse", "actions": actions}])
}

/// The character a key types, if it types one.
fn key_text(key: &str) -> Option<String> {
    if key == "Enter" {
        return Some("\r".to_string());
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(only), None) => Some(only.to_string()),
        _ => None,
    }
}

/// Letters and digits have the virtual key code of their upper-case ASCII form.
fn letter_key_code(key: &str) -> u32 {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(only), None) if only.is_ascii_alphanumeric() => only.to_ascii_uppercase() as u32,
        _ => 0,
    }
}

/// WebDriver names special keys by private-use code points.
fn webdriver_key(name: &str) -> String {
    let special = match name {
        "Backspace" => '\u{E003}',
        "Tab" => '\u{E004}',
        "Enter" => '\u{E007}',
        "Escape" => '\u{E00C}',
        "Space" => ' ',
        "PageUp" => '\u{E00E}',
        "PageDown" => '\u{E00F}',
        "End" => '\u{E010}',
        "Home" => '\u{E011}',
        "ArrowLeft" => '\u{E012}',
        "ArrowUp" => '\u{E013}',
        "ArrowRight" => '\u{E014}',
        "ArrowDown" => '\u{E015}',
        "Delete" => '\u{E017}',
        other => return other.to_string(),
    };
    special.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_typing_keys_carry_text() {
        assert_eq!(key_text("Enter").as_deref(), Some("\r"));
        assert_eq!(key_text("a").as_deref(), Some("a"));
        assert_eq!(key_text(" ").as_deref(), Some(" "));
        assert_eq!(key_text("Tab"), None);
        assert_eq!(key_text("ArrowDown"), None);
    }

    #[test]
    fn letters_get_a_key_code() {
        assert_eq!(letter_key_code("a"), 65);
        assert_eq!(letter_key_code("7"), 55);
        assert_eq!(letter_key_code("F5"), 0);
    }

    #[test]
    fn webdriver_keys_are_single_characters() {
        assert_eq!(webdriver_key("Enter"), "\u{E007}");
        assert_eq!(webdriver_key("x"), "x");
    }
}
