//! What the service says on its own, turned into log lines and snapshot fields.

use std::sync::Arc;

use base64::Engine;
use serde_json::Value;
use spider_browser::SpiderEventEmitter;
use tokio::sync::mpsc;

use crate::entry::{Entry, Pictures};
use crate::errors::from_close;
use crate::{LogKind, OrbError, SessionState};

/// The id of a metering question. It is far above any id the SDK counts up to, and
/// is the same one the SDK's TypeScript client uses for this call.
pub(crate) const METER_ID: u64 = 2_147_483_640;
const METER_ID_TEXT: &str = "2147483640";

type Handler = Box<dyn Fn(&Entry, &Value) + Send + Sync>;

/// Listen to the SDK's events for one session. `fatal` ends the session.
pub(crate) fn wire(
    emitter: &SpiderEventEmitter,
    entry: &Arc<Entry>,
    fatal: &mpsc::UnboundedSender<OrbError>,
) {
    let on = |event: &str, handler: Handler| {
        let entry = Arc::clone(entry);
        emitter.on(event, Arc::new(move |data| handler(&entry, &data)));
    };

    {
        let (entry, fatal) = (Arc::clone(entry), fatal.clone());
        emitter.on(
            "ws.close",
            Arc::new(move |data| {
                let code = data.get("code").and_then(Value::as_u64).unwrap_or(0) as u16;
                let reason = data.get("reason").and_then(Value::as_str).unwrap_or("");
                let _ = fatal.send(from_close(code, reason, entry.key()));
            }),
        );
    }
    {
        let fatal = fatal.clone();
        emitter.on(
            "ws.error",
            Arc::new(move |_| {
                // The error's own text is about sockets and frames. A person needs
                // to know only that the line dropped.
                let _ = fatal.send(OrbError::Connection("the connection dropped".into()));
            }),
        );
    }

    on(
        "recording.started",
        Box::new(|entry, _| entry.log(LogKind::Recording, "Recording started.")),
    );
    on(
        "recording.completed",
        Box::new(|entry, data| entry.log(LogKind::Recording, recording_done(data))),
    );
    on(
        "metering",
        Box::new(|entry, data| {
            let Some(used) = data.get("session_credits_used").and_then(Value::as_f64) else {
                return;
            };
            if entry.snapshot().credits_used != Some(used) {
                entry.set_credits_used(used);
                entry.log(
                    LogKind::Metering,
                    format!("This session has used {} credits.", number(used)),
                );
            }
        }),
    );
    on(
        "browser.switched",
        Box::new(|entry, data| {
            let Some(browser) = data.get("browser").and_then(Value::as_str) else {
                return;
            };
            let name = browser.to_string();
            entry.update(|snapshot| snapshot.browser = name.clone());
            entry.log(LogKind::Retry, format!("Switched to {browser}."));
        }),
    );
    on(
        "retry.attempt",
        Box::new(|entry, data| {
            let count = |name: &str| data.get(name).and_then(Value::as_u64);
            let text = match (count("attempt"), count("maxRetries")) {
                (Some(attempt), Some(most)) => format!("Trying again ({attempt} of {most})."),
                _ => "Trying again.".to_string(),
            };
            entry.log(LogKind::Retry, text);
        }),
    );
    on(
        "stealth.escalated",
        Box::new(|entry, data| {
            if let Some(level) = data.get("to").and_then(Value::as_u64) {
                let level = level.min(3) as u8;
                entry.update(|snapshot| snapshot.stealth_level = level);
                entry.log(
                    LogKind::Stealth,
                    format!("The service raised the session to level {level}."),
                );
            }
        }),
    );
    // While a session is recorded the service already sends its pictures, so they
    // double as the live view and no screenshots need to be asked for.
    on(
        "screencast.frame",
        Box::new(|entry, data| {
            if !entry.live() {
                return;
            }
            let Some(bytes) = data.get("data").and_then(Value::as_str).and_then(decode) else {
                return;
            };
            if entry.pictures() == Pictures::Polling {
                entry.set_pictures(Pictures::Recording);
            }
            let side = |name: &str| {
                let value = data.get("metadata")?.get(name)?.as_f64()?;
                (value >= 1.0).then_some(value as u32)
            };
            entry.put_frame(bytes, side("width").zip(side("height")));
        }),
    );
}

/// Look at a message before the protocol session gets it. True when it was meant
/// for this crate and should go no further.
pub(crate) fn intercept(entry: &Entry, text: &str) -> bool {
    if text.contains("\"Spider.") {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return false;
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return false;
        };
        if !method.starts_with("Spider.") {
            return false;
        }
        let params = message.get("params").unwrap_or(&Value::Null);
        let snapshot = entry.snapshot();
        let loaded = snapshot.state == SessionState::Ready && !snapshot.title.trim().is_empty();
        if let Some(line) = captcha_line(method, params, loaded) {
            entry.log(LogKind::Captcha, line);
        }
        return true;
    }
    if text.contains(METER_ID_TEXT) {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return false;
        };
        if message.get("id").and_then(Value::as_u64) != Some(METER_ID) {
            return false;
        }
        let used = message
            .get("result")
            .and_then(|result| result.get("credits_used"))
            .and_then(Value::as_f64);
        if let Some(used) = used {
            entry.set_credits_used(used);
        }
        entry.metered.notify_one();
        return true;
    }
    false
}

pub(crate) fn decode(base64_text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(base64_text)
        .ok()
}

/// The words for one of the service's CAPTCHA messages. `loaded` is true when the
/// session has a page up and no load running.
///
/// The service can take a page for a CAPTCHA when it is not one, then try to solve
/// it and give up. So the first line says what the service saw, not that the page is
/// a CAPTCHA, and a give-up on a page that has loaded reads as the end of the check,
/// not as a failure.
fn captcha_line(method: &str, params: &Value, loaded: bool) -> Option<String> {
    let kinds = params
        .get("types")
        .and_then(Value::as_array)
        .map(|types| {
            types
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|kinds| !kinds.is_empty());
    Some(match method {
        "Spider.captchaDetected" => match kinds {
            Some(kinds) => format!("Spider saw signs of a CAPTCHA ({kinds}) and is checking."),
            None => "Spider saw signs of a CAPTCHA and is checking.".to_string(),
        },
        "Spider.captchaSolving" => match params.get("round").and_then(Value::as_u64) {
            Some(round) if round > 1 => format!("Solving the CAPTCHA, try {round}."),
            _ => "Solving the CAPTCHA.".to_string(),
        },
        "Spider.captchaSolved" => "The CAPTCHA is solved.".to_string(),
        "Spider.captchaFailed" if loaded => {
            "Spider stopped checking for a CAPTCHA. The page has loaded.".to_string()
        }
        "Spider.captchaFailed" => match params.get("reason").and_then(Value::as_str) {
            // The service says this when it stops looking, whatever the cause, and a
            // page that is fine after all can be behind it.
            Some(reason) if !reason.trim().is_empty() && reason != "max rounds exceeded" => {
                format!(
                    "The CAPTCHA was not solved: {}. If the page looks right, carry on.",
                    reason.trim().trim_end_matches('.')
                )
            }
            _ => "The CAPTCHA was not solved. If the page looks right, carry on.".to_string(),
        },
        _ => return None,
    })
}

fn recording_done(data: &Value) -> String {
    let count = |name: &str| data.get(name).and_then(Value::as_u64);
    match (count("frameCount"), count("durationMs")) {
        (Some(frames), Some(ms)) => format!(
            "Recording finished: {frames} pictures over {} seconds.",
            ms.div_ceil(1000)
        ),
        _ => "Recording finished.".to_string(),
    }
}

/// A credit count without a trail of zeros.
pub(crate) fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() { "0" } else { text }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn captcha_lines_read_plainly() {
        let line = |method: &str, params: Value| captcha_line(method, &params, false);
        assert_eq!(
            line("Spider.captchaDetected", json!({"types": ["turnstile"]})).unwrap(),
            "Spider saw signs of a CAPTCHA (turnstile) and is checking."
        );
        assert_eq!(
            line("Spider.captchaSolving", json!({"round": 2})).unwrap(),
            "Solving the CAPTCHA, try 2."
        );
        assert_eq!(
            line("Spider.captchaSolved", json!({})).unwrap(),
            "The CAPTCHA is solved."
        );
        assert_eq!(
            line("Spider.captchaFailed", json!({"reason": "timed out"})).unwrap(),
            "The CAPTCHA was not solved: timed out. If the page looks right, carry on."
        );
        assert_eq!(
            line(
                "Spider.captchaFailed",
                json!({"reason": "max rounds exceeded"})
            )
            .unwrap(),
            "The CAPTCHA was not solved. If the page looks right, carry on."
        );
        assert_eq!(line("Spider.somethingElse", json!({})), None);
        // A give-up on a page that has loaded is the end of the check, not a failure.
        assert_eq!(
            captcha_line(
                "Spider.captchaFailed",
                &json!({"reason": "timed out"}),
                true
            )
            .unwrap(),
            "Spider stopped checking for a CAPTCHA. The page has loaded."
        );
    }

    #[test]
    fn numbers_drop_trailing_zeros() {
        assert_eq!(number(1.5), "1.5");
        assert_eq!(number(2.0), "2");
        assert_eq!(number(0.0), "0");
        assert_eq!(number(0.12345), "0.1235");
    }

    #[test]
    fn recordings_report_their_length() {
        assert_eq!(
            recording_done(&json!({"frameCount": 120, "durationMs": 13_500})),
            "Recording finished: 120 pictures over 14 seconds."
        );
        assert_eq!(recording_done(&json!({})), "Recording finished.");
    }
}
