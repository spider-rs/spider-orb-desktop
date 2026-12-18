//! One protocol session with the remote browser, over CDP.
//!
//! The SDK's `ProtocolAdapter` does the same job, but its `init` takes `&mut self`
//! and waits for answers that only `route_message(&self)` can deliver, so nothing
//! can feed it while it attaches. The session underneath it is public and takes
//! `&self` throughout, so this wraps it directly.

use std::sync::Arc;

use serde_json::{Value, json};
use spider_browser::Result;
use spider_browser::SpiderError;
use spider_browser::protocol::cdp_session::CDPSession;
use spider_browser::protocol::types::get_key_params;
use tokio::sync::mpsc;

pub(crate) struct Link(CDPSession);

impl Link {
    pub(crate) fn new(out: mpsc::UnboundedSender<String>, timeout_ms: u64) -> Self {
        Self(CDPSession::new(out, timeout_ms))
    }

    /// Hand over a message that came in on the socket.
    pub(crate) fn handle_message(&self, text: &str) {
        self.0.handle_message(text);
    }

    /// Open a page to work in.
    pub(crate) async fn attach(&self) -> Result<()> {
        self.0.attach_to_page().await.map(drop)
    }

    /// Hear a protocol event. Never use this for `Page.loadEventFired`,
    /// `Page.frameStoppedLoading` or `Page.domContentEventFired`: the SDK's own
    /// navigation removes every listener on those names when it finishes.
    pub(crate) fn on(&self, method: &str, handler: Arc<dyn Fn(Value) + Send + Sync>) {
        self.0.on(method, handler);
    }

    /// Send a page-scoped command and return its result.
    pub(crate) async fn command(&self, method: &str, params: Value) -> Result<Value> {
        let reply = self.0.send_to_target(method, params).await?;
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    /// The name the browser gives itself, such as `Chrome/140.0.0.0`.
    pub(crate) async fn product(&self) -> Option<String> {
        let reply = self.0.send("Browser.getVersion", json!({})).await.ok()?;
        Some(reply.get("result")?.get("product")?.as_str()?.to_string())
    }

    pub(crate) async fn navigate(&self, url: &str) -> Result<()> {
        self.0.navigate(url).await
    }

    pub(crate) async fn reload(&self) -> Result<()> {
        self.command("Page.reload", json!({})).await.map(drop)
    }

    pub(crate) async fn evaluate(&self, expression: &str) -> Result<Value> {
        self.0.evaluate(expression).await
    }

    pub(crate) async fn html(&self) -> Result<String> {
        self.0.get_html().await
    }

    /// A PNG of the page, base64 encoded.
    pub(crate) async fn screenshot(&self) -> Result<String> {
        self.0.capture_screenshot().await
    }

    /// A picture for the live view, base64 encoded. It is a JPEG, which is a fraction
    /// of a PNG's size. It shows the part of the page that is scrolled into view: by
    /// default the service sends the whole page, and clicks on that would miss.
    pub(crate) async fn live_picture(&self) -> Result<String> {
        let result = self
            .command(
                "Page.captureScreenshot",
                json!({
                    "format": "jpeg",
                    "quality": 70,
                    "captureBeyondViewport": false,
                }),
            )
            .await?;
        result
            .get("data")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| SpiderError::Protocol("the screenshot came back empty".into()))
    }

    pub(crate) async fn click(&self, x: f64, y: f64) -> Result<()> {
        self.0.click_point(x, y).await
    }

    /// The second click of a double click. The SDK's own double click sends both, and
    /// the page has already had the first one.
    pub(crate) async fn second_click(&self, x: f64, y: f64) -> Result<()> {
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

    pub(crate) async fn hover(&self, x: f64, y: f64) -> Result<()> {
        self.0.hover_point(x, y).await
    }

    pub(crate) async fn insert_text(&self, text: &str) -> Result<()> {
        self.0.insert_text(text).await
    }

    /// Press and release one key, named as the DOM names it.
    pub(crate) async fn press_key(&self, name: &str) -> Result<()> {
        let (key, code, key_code) = get_key_params(name);
        let key_code = if key_code == 0 {
            letter_key_code(key)
        } else {
            key_code
        };
        // The SDK's own key press sends the key's name as its text, which would type
        // the word "Enter" into a field. Only keys that produce a character carry
        // text here.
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

    /// Turn the wheel by `dx`, `dy` CSS pixels with the pointer at `x`, `y`.
    pub(crate) async fn scroll(&self, x: f64, y: f64, dx: f64, dy: f64) -> Result<()> {
        self.command(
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
        .map(drop)
    }

    pub(crate) async fn set_viewport(&self, width: u32, height: u32) -> Result<()> {
        self.0.set_viewport(width, height, 1.0, false).await
    }

    pub(crate) fn destroy(&self) {
        self.0.destroy();
    }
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
}
