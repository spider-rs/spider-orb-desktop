//! `Sessions` against `orb_fixture`. Nothing here touches the network beyond
//! 127.0.0.1, and no test uses tokio: every future is driven by the small executor
//! below, which is also the proof that the futures do not need tokio to be awaited.

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use orb_core::{
    Browser, Captcha, Command, Config, FrameFormat, LogKind, OrbError, Reply, Request, SessionId,
    SessionOptions, SessionState, Sessions, Update,
};
use orb_fixture::{Fixture, Page};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(10);

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Run a future on this thread with nothing but park and unpark.
fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    let deadline = Instant::now() + WAIT * 3;
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        assert!(Instant::now() < deadline, "a future never finished");
        thread::park_timeout(Duration::from_millis(50));
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn config(fixture: &Fixture) -> Config {
    let mut config = Config::new(fixture.key());
    config.server_url = Some(fixture.url());
    config.frame_interval = Duration::from_millis(20);
    config
}

fn sessions(fixture: &Fixture) -> Sessions {
    Sessions::new(config(fixture)).unwrap()
}

/// A fixture, sessions on it, and one session that is ready.
fn ready() -> (Fixture, Sessions, SessionId) {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let id = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(id)).unwrap();
    (fixture, sessions, id)
}

fn log_has(sessions: &Sessions, id: SessionId, kind: LogKind, part: &str) -> bool {
    sessions
        .log(id)
        .iter()
        .any(|line| line.kind == kind && line.text.contains(part))
}

fn last_call(fixture: &Fixture, method: &str) -> Value {
    fixture
        .calls_to(method)
        .pop()
        .unwrap_or_else(|| panic!("no call to {method}"))
}

#[test]
fn a_session_connects_and_becomes_ready() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let mut updates = sessions.subscribe();

    let id = sessions.open(SessionOptions::default()).unwrap();
    assert_eq!(updates.try_next(), Some(Update::Opened(id)));

    let snapshot = block_on(sessions.ready(id)).unwrap();
    assert_eq!(snapshot.state, SessionState::Ready);
    assert_eq!(snapshot.id, id);
    assert_eq!(snapshot.url, "");
    // The service was left to choose, and the browser said what it is.
    assert_eq!(snapshot.browser, "chrome");
    assert!(log_has(&sessions, id, LogKind::Info, "Connected"));
    assert_eq!(sessions.list().len(), 1);

    let query = &fixture.connections()[0];
    assert_eq!(query["token"], fixture.key());
    assert_eq!(query["mode"], "cua");
    assert_eq!(query["ai_captcha"], "solve");
    assert!(!query.contains_key("browser"));
    assert_eq!(
        last_call(&fixture, "Emulation.setDeviceMetricsOverride")["width"],
        1280
    );
}

#[test]
fn the_chosen_options_reach_the_service() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let id = sessions
        .open(SessionOptions {
            browser: Browser::Chrome,
            stealth: 2,
            country: Some("us".into()),
            captcha: Captcha::Off,
            record: true,
            viewport: (800, 600),
            ..SessionOptions::default()
        })
        .unwrap();
    let snapshot = block_on(sessions.ready(id)).unwrap();
    assert_eq!(snapshot.browser, "chrome");
    assert_eq!(snapshot.stealth_level, 2);

    let query = &fixture.connections()[0];
    assert_eq!(query["browser"], "chrome");
    assert_eq!(query["s"], "2");
    assert_eq!(query["country"], "US");
    assert_eq!(query["record"], "true");
    // Left out, the service would solve.
    assert_eq!(query["ai_captcha"], "false");
    let size = last_call(&fixture, "Emulation.setDeviceMetricsOverride");
    assert_eq!(
        (size["width"].clone(), size["height"].clone()),
        (json!(800), json!(600))
    );
}

#[test]
fn a_country_must_be_two_letters() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let opened = sessions.open(SessionOptions {
        country: Some("US&mode=x".into()),
        ..SessionOptions::default()
    });
    assert!(matches!(opened, Err(OrbError::Other(_))));
    assert!(sessions.list().is_empty());
}

#[test]
fn navigate_adds_https_and_tracks_the_page() {
    let (fixture, sessions, id) = ready();
    fixture.page("https://example.com", Page::new("Example"));

    sessions.send(id, Command::Navigate("example.com".into()));
    until("the page to load", || {
        sessions.get(id).unwrap().title == "Example"
    });

    let snapshot = sessions.get(id).unwrap();
    assert_eq!(snapshot.url, "https://example.com");
    assert_eq!(snapshot.state, SessionState::Ready);
    assert_eq!(
        fixture.calls_to("Page.navigate"),
        vec![json!({"url": "https://example.com"})]
    );
    assert!(log_has(
        &sessions,
        id,
        LogKind::Navigation,
        "Loading https://example.com"
    ));
    until("the loaded line", || {
        log_has(&sessions, id, LogKind::Navigation, "Loaded Example")
    });
}

#[test]
fn a_session_opened_on_a_page_is_ready_once_it_has_loaded() {
    let fixture = Fixture::start();
    fixture.page("https://example.com/start", Page::new("Start"));
    let sessions = sessions(&fixture);
    let id = sessions
        .open(SessionOptions {
            url: Some("example.com/start".into()),
            ..SessionOptions::default()
        })
        .unwrap();
    let snapshot = block_on(sessions.ready(id)).unwrap();
    assert_eq!(snapshot.url, "https://example.com/start");
    assert_eq!(snapshot.title, "Start");
    // The address is also given to the service when connecting.
    assert_eq!(fixture.connections()[0]["url"], "https://example.com/start");
}

#[test]
fn a_page_that_does_not_load_writes_an_error_and_stays_open() {
    let (_fixture, sessions, id) = ready();
    sessions.send(id, Command::Navigate("nowhere.invalid".into()));
    until("the error line", || {
        log_has(&sessions, id, LogKind::Error, "The page did not load")
    });
    assert!(log_has(
        &sessions,
        id,
        LogKind::Error,
        "ERR_NAME_NOT_RESOLVED"
    ));
    until("the session to be ready again", || {
        sessions.get(id).unwrap().state == SessionState::Ready
    });
    assert!(matches!(
        sessions.load_failure(id),
        Some(OrbError::Navigation(_))
    ));
    // The next page that loads clears it.
    sessions.send(id, Command::Navigate("example.com".into()));
    block_on(sessions.request(id, Request::Html)).unwrap();
    assert_eq!(sessions.load_failure(id), None);
}

#[test]
fn a_click_that_loads_a_page_is_tracked() {
    let (fixture, sessions, id) = ready();
    fixture.page(
        "https://example.com/",
        Page::new("Home").link(100.0, 100.0, 50.0, 20.0, "https://example.com/next"),
    );
    fixture.page("https://example.com/next", Page::new("Next"));
    sessions.send(id, Command::Navigate("https://example.com/".into()));
    sessions.send(id, Command::Click { x: 110.0, y: 105.0 });

    until("the click to be followed", || {
        let snapshot = sessions.get(id).unwrap();
        snapshot.url == "https://example.com/next" && snapshot.title == "Next"
    });

    sessions.send(id, Command::Back);
    until("the way back", || sessions.get(id).unwrap().title == "Home");
    sessions.send(id, Command::Forward);
    until("the way forward", || {
        sessions.get(id).unwrap().title == "Next"
    });
    sessions.send(id, Command::Reload);
    until("the reload", || !fixture.calls_to("Page.reload").is_empty());
    until("ready after the reload", || {
        sessions.get(id).unwrap().state == SessionState::Ready
    });
}

#[test]
fn live_pictures_arrive_and_stop_when_asked() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let mut updates = sessions.subscribe();
    let id = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(id)).unwrap();

    until("a picture", || sessions.frame(id).is_some());
    let frame = sessions.frame(id).unwrap();
    assert_eq!(frame.format, FrameFormat::Jpeg);
    assert_eq!(&frame.bytes[..], &orb_fixture::jpeg()[..]);
    assert_eq!((frame.width, frame.height), (1280, 800));
    assert!(sessions.get(id).unwrap().live);
    assert!(!fixture.calls_to("Page.startScreencast").is_empty());

    // Each picture is acknowledged, which is what brings the next one.
    until("more pictures", || sessions.frame(id).unwrap().seq >= 3);
    assert_eq!(
        sessions.get(id).unwrap().frame_seq,
        sessions.frame(id).unwrap().seq
    );
    assert!(!fixture.calls_to("Page.screencastFrameAck").is_empty());
    let mut heard = false;
    while let Some(update) = updates.try_next() {
        heard |= update == Update::Frame(id);
    }
    assert!(heard, "no frame update was sent");

    sessions.send(id, Command::SetLive(false));
    until("the screencast to stop", || {
        !fixture.calls_to("Page.stopScreencast").is_empty()
    });
    until("the snapshot to say so", || !sessions.get(id).unwrap().live);
    let stopped_at = sessions.frame(id).unwrap().seq;
    thread::sleep(Duration::from_millis(250));
    assert_eq!(sessions.frame(id).unwrap().seq, stopped_at);
    // Screenshots were never used, live or not.
    assert!(fixture.calls_to("Page.captureScreenshot").is_empty());

    sessions.send(id, Command::SetLive(true));
    until("pictures to come back", || {
        sessions.frame(id).unwrap().seq > stopped_at
    });
}

#[test]
fn without_a_screencast_pictures_come_from_screenshots() {
    let fixture = Fixture::start();
    fixture.set_screencast(false);
    let sessions = sessions(&fixture);
    let id = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(id)).unwrap();

    until("a few pictures", || {
        sessions.frame(id).is_some_and(|frame| frame.seq >= 3)
    });
    let frame = sessions.frame(id).unwrap();
    assert_eq!(frame.format, FrameFormat::Jpeg);
    assert_eq!((frame.width, frame.height), (1280, 800));
    let asked = last_call(&fixture, "Page.captureScreenshot");
    assert_eq!(asked["format"], "jpeg");
    // Only what is scrolled into view. The whole page would not match the clicks.
    assert_eq!(asked["captureBeyondViewport"], false);

    sessions.send(id, Command::SetLive(false));
    until("the snapshot to say so", || !sessions.get(id).unwrap().live);
    // One screenshot may already be on its way when the stop lands.
    thread::sleep(Duration::from_millis(100));
    let taken = fixture.calls_to("Page.captureScreenshot").len();
    let stopped_at = sessions.frame(id).unwrap().seq;
    thread::sleep(Duration::from_millis(250));
    assert_eq!(fixture.calls_to("Page.captureScreenshot").len(), taken);
    assert_eq!(sessions.frame(id).unwrap().seq, stopped_at);
}

#[test]
fn a_session_opened_without_pictures_never_starts_them() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let id = sessions.open(SessionOptions::default()).unwrap();
    // Sent before the socket is up, so it is waiting when the session starts.
    sessions.send(id, Command::SetLive(false));
    block_on(sessions.ready(id)).unwrap();
    block_on(sessions.request(id, Request::Html)).unwrap();
    assert!(fixture.calls_to("Page.startScreencast").is_empty());
    assert!(fixture.calls_to("Page.captureScreenshot").is_empty());
    assert!(sessions.frame(id).is_none());
    assert!(!sessions.get(id).unwrap().live);
}

#[test]
fn input_reaches_the_page_with_the_right_numbers() {
    let (fixture, sessions, id) = ready();
    sessions.send(id, Command::SetLive(false));
    let mouse = |kind: &str| -> Vec<Value> {
        fixture
            .calls_to("Input.dispatchMouseEvent")
            .into_iter()
            .filter(|call| call["type"] == kind)
            .collect()
    };
    // A request is answered only after everything sent before it has run.
    let settle = || block_on(sessions.request(id, Request::Html)).unwrap();

    sessions.send(id, Command::Click { x: 10.5, y: 20.25 });
    settle();
    let pressed = mouse("mousePressed");
    assert_eq!(pressed.len(), 1);
    assert_eq!(pressed[0]["x"], 10.5);
    assert_eq!(pressed[0]["y"], 20.25);
    assert_eq!(pressed[0]["button"], "left");
    assert_eq!(pressed[0]["clickCount"], 1);
    let released = mouse("mouseReleased");
    assert_eq!(
        (released[0]["x"].clone(), released[0]["y"].clone()),
        (json!(10.5), json!(20.25))
    );

    // A double click is a click and then its second half, and the page must see two
    // presses, not three.
    fixture.clear_calls();
    sessions.send(id, Command::Click { x: 300.0, y: 400.0 });
    sessions.send(id, Command::DoubleClick { x: 300.0, y: 400.0 });
    settle();
    for kind in ["mousePressed", "mouseReleased"] {
        let counts: Vec<_> = mouse(kind)
            .iter()
            .map(|call| call["clickCount"].clone())
            .collect();
        assert_eq!(counts, [json!(1), json!(2)], "{kind}");
    }
    let pressed = mouse("mousePressed");
    assert_eq!(
        (pressed[1]["x"].clone(), pressed[1]["y"].clone()),
        (json!(300.0), json!(400.0))
    );

    fixture.clear_calls();
    sessions.send(id, Command::Hover { x: 640.0, y: 2.0 });
    settle();
    let moved = mouse("mouseMoved");
    assert_eq!(moved.len(), 1);
    assert_eq!(
        (moved[0]["x"].clone(), moved[0]["y"].clone()),
        (json!(640.0), json!(2.0))
    );
    assert!(mouse("mousePressed").is_empty());

    // The wheel turns where the pointer was last put.
    sessions.send(
        id,
        Command::Scroll {
            dx: -3.0,
            dy: 120.0,
        },
    );
    settle();
    let wheel = mouse("mouseWheel");
    assert_eq!(wheel.len(), 1);
    assert_eq!(
        (wheel[0]["x"].clone(), wheel[0]["y"].clone()),
        (json!(640.0), json!(2.0))
    );
    assert_eq!(wheel[0]["deltaX"], -3.0);
    assert_eq!(wheel[0]["deltaY"], 120.0);

    sessions.send(id, Command::Type("hello there".into()));
    settle();
    assert_eq!(
        fixture.calls_to("Input.insertText"),
        vec![json!({"text": "hello there"})]
    );

    sessions.send(id, Command::Key("Enter".into()));
    sessions.send(id, Command::Key("ArrowDown".into()));
    settle();
    let keys = fixture.calls_to("Input.dispatchKeyEvent");
    assert_eq!(keys.len(), 4);
    assert_eq!(keys[0]["type"], "keyDown");
    assert_eq!(keys[0]["key"], "Enter");
    assert_eq!(keys[0]["text"], "\r");
    assert_eq!(keys[0]["windowsVirtualKeyCode"], 13);
    assert_eq!(keys[1]["type"], "keyUp");
    // A key that types nothing must not carry text, or its name would be typed.
    assert_eq!(keys[2]["type"], "rawKeyDown");
    assert_eq!(keys[2]["key"], "ArrowDown");
    assert!(keys[2].get("text").is_none());
    assert_eq!(keys[2]["windowsVirtualKeyCode"], 40);

    sessions.send(
        id,
        Command::Resize {
            width: 900,
            height: 700,
        },
    );
    settle();
    let size = last_call(&fixture, "Emulation.setDeviceMetricsOverride");
    assert_eq!(
        (size["width"].clone(), size["height"].clone()),
        (json!(900), json!(700))
    );
    assert_eq!(sessions.get(id).unwrap().options.viewport, (900, 700));
}

#[test]
fn requests_read_the_page() {
    let (fixture, sessions, id) = ready();
    fixture.page(
        "https://example.com/item",
        Page::new("Item")
            .html("<html><body><p>one item</p></body></html>")
            .data(json!({"name": "Item", "price": "4.00"})),
    );
    sessions.send(id, Command::Navigate("https://example.com/item".into()));

    let html = block_on(sessions.request(id, Request::Html)).unwrap();
    assert_eq!(
        html,
        Reply::Html("<html><body><p>one item</p></body></html>".into())
    );
    let shot = block_on(sessions.request(id, Request::Screenshot)).unwrap();
    assert_eq!(shot, Reply::Screenshot(orb_fixture::png()));
    let data = block_on(sessions.request(id, Request::Scrape)).unwrap();
    assert_eq!(
        data,
        Reply::Scrape(json!({"name": "Item", "price": "4.00"}))
    );
    assert_eq!(
        last_call(&fixture, "Spider.scrape"),
        json!({"aiFallback": true})
    );
}

#[test]
fn what_the_service_says_becomes_log_lines() {
    let (fixture, sessions, id) = ready();
    fixture.emit(
        "Spider.captchaDetected",
        json!({"types": ["turnstile"], "url": "https://example.com"}),
    );
    fixture.emit(
        "Spider.captchaSolving",
        json!({"types": ["turnstile"], "round": 1}),
    );
    fixture.emit(
        "Spider.captchaSolved",
        json!({"url": "https://example.com"}),
    );
    fixture.emit("Spider.recordingStarted", json!({"sessionId": "r1"}));
    fixture.emit(
        "Spider.recordingCompleted",
        json!({"sessionId": "r1", "frameCount": 12, "durationMs": 3000}),
    );
    fixture.emit("Spider.metering", json!({"credits_used": 2.5}));

    until("the metering line", || {
        log_has(&sessions, id, LogKind::Metering, "2.5 credits")
    });
    assert!(log_has(
        &sessions,
        id,
        LogKind::Captcha,
        "signs of a CAPTCHA (turnstile)"
    ));
    assert!(log_has(
        &sessions,
        id,
        LogKind::Captcha,
        "Solving the CAPTCHA"
    ));
    assert!(log_has(
        &sessions,
        id,
        LogKind::Captcha,
        "The CAPTCHA is solved"
    ));
    assert!(log_has(
        &sessions,
        id,
        LogKind::Recording,
        "Recording started"
    ));
    assert!(log_has(
        &sessions,
        id,
        LogKind::Recording,
        "12 pictures over 3 seconds"
    ));
    assert_eq!(sessions.get(id).unwrap().credits_used, Some(2.5));

    // The lines are in the order the service sent them.
    let captcha: Vec<_> = sessions
        .log(id)
        .into_iter()
        .filter(|line| line.kind == LogKind::Captcha)
        .map(|line| line.text)
        .collect();
    assert_eq!(captcha.len(), 3);
    assert!(captcha[0].contains("signs of"));
    assert!(captcha[2].contains("solved"));
}

/// The service can take a page for a CAPTCHA when it is not one, try to solve it and
/// give up after the page has loaded. That reads as the end of a check, not a failure.
#[test]
fn a_captcha_given_up_on_a_page_that_loaded_is_not_a_failure() {
    let (fixture, sessions, id) = ready();
    until("the page title", || {
        sessions
            .get(id)
            .is_some_and(|s| s.state == SessionState::Ready && !s.title.is_empty())
    });
    fixture.emit("Spider.captchaSolving", json!({"round": 1}));
    fixture.emit(
        "Spider.captchaFailed",
        json!({"reason": "max rounds exceeded"}),
    );
    until("the end of the check", || {
        log_has(&sessions, id, LogKind::Captcha, "The page has loaded")
    });
    assert!(!log_has(&sessions, id, LogKind::Captcha, "not solved"));
}

#[test]
fn a_recorded_session_uses_the_recording_for_its_pictures() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let id = sessions
        .open(SessionOptions {
            record: true,
            ..SessionOptions::default()
        })
        .unwrap();
    block_on(sessions.ready(id)).unwrap();
    until("a screenshot", || sessions.frame(id).is_some());
    // A second screencast could cut the recording's own, so none is started.
    assert!(fixture.calls_to("Page.startScreencast").is_empty());

    fixture.emit(
        "Spider.screencastFrame",
        json!({
            "data": orb_fixture::PNG_BASE64,
            "timestamp": 1,
            "frameIndex": 0,
            "metadata": {"offsetTop": 0, "pageScaleFactor": 1, "width": 640, "height": 400},
        }),
    );
    until("the recording's picture", || {
        sessions
            .frame(id)
            .is_some_and(|frame| frame.format == FrameFormat::Png)
    });
    let frame = sessions.frame(id).unwrap();
    assert_eq!((frame.width, frame.height), (640, 400));

    // Once the recording feeds the view, screenshots stop.
    thread::sleep(Duration::from_millis(100));
    let taken = fixture.calls_to("Page.captureScreenshot").len();
    thread::sleep(Duration::from_millis(200));
    assert_eq!(fixture.calls_to("Page.captureScreenshot").len(), taken);
}

#[test]
fn close_ends_the_session_and_remove_forgets_it() {
    let fixture = Fixture::start();
    fixture.set_credits_used(3.25);
    let sessions = sessions(&fixture);
    let mut updates = sessions.subscribe();
    let id = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(id)).unwrap();
    assert_eq!(fixture.open_sockets(), 1);

    sessions.send(id, Command::Close);
    until("the session to close", || {
        sessions.get(id).unwrap().state == SessionState::Closed
    });
    until("the socket to close", || fixture.open_sockets() == 0);
    let snapshot = sessions.get(id).unwrap();
    assert!(!snapshot.live);
    // The cost was asked for one last time on the way out.
    assert_eq!(snapshot.credits_used, Some(3.25));
    assert!(log_has(&sessions, id, LogKind::Info, "Session closed"));

    // Ended sessions answer nothing, and stay readable until removed.
    assert_eq!(
        block_on(sessions.request(id, Request::Html)),
        Err(OrbError::Ended)
    );
    assert_eq!(block_on(sessions.ready(id)), Err(OrbError::Ended));
    sessions.send(id, Command::Reload);
    assert_eq!(sessions.list().len(), 1);

    sessions.remove(id);
    assert!(sessions.get(id).is_none());
    assert!(sessions.log(id).is_empty());
    assert!(sessions.frame(id).is_none());
    assert_eq!(
        block_on(sessions.request(id, Request::Html)),
        Err(OrbError::NoSession(id))
    );
    assert_eq!(block_on(sessions.ready(id)), Err(OrbError::NoSession(id)));

    let mut seen = Vec::new();
    while let Some(update) = updates.try_next() {
        if matches!(update, Update::Ended(_) | Update::Removed(_)) {
            seen.push(update);
        }
    }
    assert_eq!(seen, vec![Update::Ended(id), Update::Removed(id)]);
}

#[test]
fn close_does_not_wait_for_the_connection_or_the_page() {
    let fixture = Fixture::start();
    fixture.stall(true);
    let sessions = sessions(&fixture);
    let closes_at_once = |id| {
        let asked = Instant::now();
        sessions.send(id, Command::Close);
        until("the session to close", || {
            sessions.get(id).unwrap().state == SessionState::Closed
        });
        assert!(asked.elapsed() < Duration::from_secs(2));
        until("the socket to close", || fixture.open_sockets() == 0);
    };

    // Still connecting: the page that was asked for is never loaded.
    let id = sessions
        .open(SessionOptions {
            url: Some("https://example.com".into()),
            ..SessionOptions::default()
        })
        .unwrap();
    until("the socket", || fixture.open_sockets() == 1);
    assert_eq!(sessions.get(id).unwrap().state, SessionState::Connecting);
    closes_at_once(id);
    assert!(fixture.calls_to("Page.navigate").is_empty());

    // In the middle of a load.
    fixture.stall(false);
    let id = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(id)).unwrap();
    fixture.stall(true);
    sessions.send(id, Command::Navigate("https://example.com".into()));
    until("the load to start", || {
        sessions.get(id).unwrap().state == SessionState::Loading
    });
    closes_at_once(id);
}

#[test]
fn removing_an_open_session_closes_it_first() {
    let (fixture, sessions, id) = ready();
    let mut updates = sessions.subscribe();
    sessions.remove(id);
    assert!(sessions.get(id).is_none());
    until("the socket to close", || fixture.open_sockets() == 0);
    let mut seen = Vec::new();
    until("both updates", || {
        while let Some(update) = updates.try_next() {
            if matches!(update, Update::Ended(_) | Update::Removed(_)) {
                seen.push(update);
            }
        }
        seen.len() == 2
    });
    assert_eq!(seen, vec![Update::Ended(id), Update::Removed(id)]);
}

#[test]
fn close_all_does_not_wait_for_a_silent_service() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let first = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(first)).unwrap();
    // The second session connects and then hears nothing back.
    fixture.stall(true);
    let second = sessions.open(SessionOptions::default()).unwrap();
    until("the second socket", || fixture.open_sockets() == 2);
    assert_eq!(
        sessions.get(second).unwrap().state,
        SessionState::Connecting
    );
    // A slow command is in the way of anything queued behind it.
    sessions.send(first, Command::Navigate("https://example.com".into()));

    let asked = Instant::now();
    sessions.close_all();
    assert!(asked.elapsed() < Duration::from_millis(500));
    until("both to close", || {
        sessions
            .list()
            .iter()
            .all(|snapshot| snapshot.state == SessionState::Closed)
    });
    until("the sockets to close", || fixture.open_sockets() == 0);
}

#[test]
fn a_wrong_key_is_an_auth_error() {
    let fixture = Fixture::start();
    let mut config = config(&fixture);
    config.api_key = "not-the-key".into();
    let sessions = Sessions::new(config).unwrap();

    let id = sessions.open(SessionOptions::default()).unwrap();
    assert_eq!(block_on(sessions.ready(id)), Err(OrbError::Auth));
    let snapshot = sessions.get(id).unwrap();
    assert_eq!(
        snapshot.state,
        SessionState::Failed(OrbError::Auth.to_string())
    );
    assert!(log_has(
        &sessions,
        id,
        LogKind::Error,
        "did not accept this API key"
    ));
    // A refused key is not tried again.
    assert_eq!(fixture.connections().len(), 1);

    // The service can also refuse by closing the socket with its own code.
    fixture.close_wrong_keys(true);
    let id = sessions.open(SessionOptions::default()).unwrap();
    assert_eq!(block_on(sessions.ready(id)), Err(OrbError::Auth));
}

#[test]
fn refusals_map_to_their_own_errors() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    for (status, expected) in [
        (402, OrbError::OutOfCredits),
        (429, OrbError::RateLimit),
        (403, OrbError::Auth),
    ] {
        fixture.reject_with(Some(status));
        let id = sessions.open(SessionOptions::default()).unwrap();
        assert_eq!(block_on(sessions.ready(id)), Err(expected));
    }
}

#[test]
fn a_dropped_socket_fails_the_session() {
    let (fixture, sessions, id) = ready();
    let mut updates = sessions.subscribe();
    fixture.drop_sockets();
    until("the session to fail", || {
        matches!(sessions.get(id).unwrap().state, SessionState::Failed(_))
    });
    let SessionState::Failed(text) = sessions.get(id).unwrap().state else {
        unreachable!();
    };
    assert!(text.starts_with("Could not reach Spider"), "{text}");
    assert!(log_has(
        &sessions,
        id,
        LogKind::Error,
        "Could not reach Spider"
    ));
    assert!(matches!(
        block_on(sessions.ready(id)),
        Err(OrbError::Connection(_))
    ));
    assert_eq!(
        block_on(sessions.request(id, Request::Html)),
        Err(OrbError::Ended)
    );
    until("the ended update", || {
        std::iter::from_fn(|| updates.try_next()).any(|update| update == Update::Ended(id))
    });
}

#[test]
fn a_close_code_from_the_service_says_why() {
    let (fixture, sessions, id) = ready();
    fixture.close_sockets(4002, "insufficient credits");
    until("the session to fail", || {
        matches!(sessions.get(id).unwrap().state, SessionState::Failed(_))
    });
    assert_eq!(block_on(sessions.ready(id)), Err(OrbError::OutOfCredits));
}

#[test]
fn only_so_many_sessions_may_be_open() {
    let fixture = Fixture::start();
    let mut config = config(&fixture);
    config.max_sessions = 2;
    let sessions = Sessions::new(config).unwrap();

    let first = sessions.open(SessionOptions::default()).unwrap();
    let second = sessions.open(SessionOptions::default()).unwrap();
    assert_ne!(first, second);
    assert_eq!(
        sessions.open(SessionOptions::default()),
        Err(OrbError::TooMany(2))
    );

    // An ended session no longer counts, even before it is removed.
    block_on(sessions.ready(first)).unwrap();
    sessions.send(first, Command::Close);
    until("the first to close", || {
        sessions.get(first).unwrap().state == SessionState::Closed
    });
    let mut third = sessions.open(SessionOptions::default());
    let deadline = Instant::now() + WAIT;
    while third.is_err() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
        third = sessions.open(SessionOptions::default());
    }
    let third = third.unwrap();
    assert!(third > second, "ids are never reused");
    assert_eq!(sessions.list().len(), 3);
}

#[test]
fn the_key_is_never_shown() {
    const SECRET: &str = "test-key-not-real";
    let fixture = Fixture::start_with_key(SECRET);
    let mut config = config(&fixture);
    assert!(!format!("{config:?}").contains(SECRET));
    config.max_sessions = 1;
    let sessions = Sessions::new(config).unwrap();
    let mut shown = Vec::new();

    // A working session, ended by a dropped socket.
    let id = sessions.open(SessionOptions::default()).unwrap();
    block_on(sessions.ready(id)).unwrap();
    sessions.send(id, Command::Navigate("nowhere.invalid".into()));
    block_on(sessions.request(id, Request::Html)).unwrap();
    shown.push(format!("{:?}", sessions.open(SessionOptions::default())));
    fixture.close_sockets(1011, &format!("failed for token={SECRET}"));
    until("the session to fail", || {
        matches!(sessions.get(id).unwrap().state, SessionState::Failed(_))
    });
    shown.push(format!("{:?}", block_on(sessions.ready(id))));
    shown.push(format!("{:?}", sessions.get(id)));
    shown.push(format!("{:?}", sessions.log(id)));
    sessions.remove(id);

    // A session the service refuses outright.
    fixture.reject_with(Some(500));
    let id = sessions.open(SessionOptions::default()).unwrap();
    let refused = block_on(sessions.ready(id));
    assert!(
        matches!(refused, Err(OrbError::Connection(_))),
        "{refused:?}"
    );
    shown.push(format!("{refused:?}"));
    shown.push(refused.unwrap_err().to_string());
    shown.push(format!("{:?}", sessions.get(id)));
    shown.push(format!("{:?}", sessions.log(id)));
    assert!(log_has(&sessions, id, LogKind::Retry, "Trying again"));

    for text in &shown {
        assert!(!text.contains(SECRET), "the key is in: {text}");
    }
    // The key did reach the service, so the checks above were looking for the
    // right thing.
    assert_eq!(fixture.connections()[0]["token"], SECRET);
}

#[test]
fn a_session_that_is_not_there_says_so() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let nobody = SessionId(99);
    assert!(sessions.get(nobody).is_none());
    assert!(sessions.log(nobody).is_empty());
    assert!(sessions.frame(nobody).is_none());
    sessions.send(nobody, Command::Reload);
    sessions.remove(nobody);
    assert_eq!(
        block_on(sessions.request(nobody, Request::Html)),
        Err(OrbError::NoSession(nobody))
    );
    assert_eq!(
        block_on(sessions.ready(nobody)),
        Err(OrbError::NoSession(nobody))
    );
}

#[test]
fn the_update_stream_ends_with_the_last_handle() {
    let fixture = Fixture::start();
    let sessions = sessions(&fixture);
    let other = sessions.clone();
    let mut updates = sessions.subscribe();
    let id = other.open(SessionOptions::default()).unwrap();
    assert_eq!(block_on(updates.next()), Some(Update::Opened(id)));
    block_on(other.ready(id)).unwrap();

    drop(sessions);
    drop(other);
    let ended = block_on(async {
        while updates.next().await.is_some() {}
        true
    });
    assert!(ended);
    until("the socket to close", || fixture.open_sockets() == 0);
}

/// Every mouse event of one kind that the fixture was sent.
fn mouse(fixture: &Fixture, kind: &str) -> Vec<Value> {
    fixture
        .calls_to("Input.dispatchMouseEvent")
        .into_iter()
        .filter(|call| call["type"] == kind)
        .collect()
}

#[test]
fn a_new_address_takes_the_place_of_a_load_that_hangs() {
    let (fixture, sessions, id) = ready();
    fixture.page("https://example.com/next", Page::new("Next"));
    fixture.leave_unanswered(&["Page.navigate"]);
    sessions.send(id, Command::Navigate("https://example.com/slow".into()));
    until("the slow load", || {
        fixture.calls_to("Page.navigate").len() == 1
    });

    // Input goes through while the page loads.
    sessions.send(id, Command::Click { x: 5.0, y: 6.0 });
    until("the click", || !mouse(&fixture, "mouseReleased").is_empty());
    assert_eq!(sessions.get(id).unwrap().state, SessionState::Loading);

    fixture.leave_unanswered(&[]);
    let asked = Instant::now();
    sessions.send(id, Command::Navigate("https://example.com/next".into()));
    until("the next page", || {
        let now = sessions.get(id).unwrap();
        now.title == "Next" && now.state == SessionState::Ready
    });
    assert!(asked.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_load_can_be_stopped() {
    let (fixture, sessions, id) = ready();
    // The page is told to stop as well, and whether it answers makes no difference.
    fixture.leave_unanswered(&["Page.navigate", "Page.stopLoading"]);
    sessions.send(id, Command::Navigate("https://example.com/slow".into()));
    until("the load to start", || {
        sessions.get(id).unwrap().state == SessionState::Loading
    });
    let asked = Instant::now();
    sessions.send(id, Command::Stop);
    until("the load to stop", || {
        sessions.get(id).unwrap().state == SessionState::Ready
    });
    assert!(asked.elapsed() < Duration::from_secs(2));
    assert!(log_has(&sessions, id, LogKind::Navigation, "Stopped"));
    until("the page to be told", || {
        !fixture.calls_to("Page.stopLoading").is_empty()
    });

    // With nothing loading there is nothing to stop, and nothing is said.
    let lines = sessions.log(id).len();
    sessions.send(id, Command::Stop);
    block_on(sessions.request(id, Request::Html)).unwrap();
    assert_eq!(sessions.log(id).len(), lines);
}

#[test]
fn a_page_that_ignores_a_click_holds_up_neither_the_next_address_nor_closing() {
    let (fixture, sessions, id) = ready();
    fixture.page("https://example.com/next", Page::new("Next"));
    fixture.leave_unanswered(&["Input.dispatchMouseEvent"]);
    // Four clicks share one wait. With a wait for each this would take a minute.
    for _ in 0..4 {
        sessions.send(id, Command::Click { x: 5.0, y: 6.0 });
    }
    // The button goes down and up even though no answer comes.
    until("the whole click", || {
        !mouse(&fixture, "mouseReleased").is_empty()
    });
    until("the page to count as busy", || {
        sessions.get(id).unwrap().busy
    });

    let asked = Instant::now();
    sessions.send(id, Command::Navigate("https://example.com/next".into()));
    until("the next page", || {
        let now = sessions.get(id).unwrap();
        now.title == "Next" && now.state == SessionState::Ready
    });
    assert!(asked.elapsed() < Duration::from_secs(4));
    assert!(!sessions.get(id).unwrap().busy);

    sessions.send(id, Command::Click { x: 5.0, y: 6.0 });
    let asked = Instant::now();
    sessions.send(id, Command::Close);
    until("the session to close", || {
        sessions.get(id).unwrap().state == SessionState::Closed
    });
    assert!(asked.elapsed() < Duration::from_secs(4));
}

#[test]
fn a_fast_scroll_arrives_whole_in_few_calls() {
    let (fixture, sessions, id) = ready();
    for _ in 0..200 {
        sessions.send(id, Command::Scroll { dx: 0.0, dy: 12.0 });
    }
    block_on(sessions.request(id, Request::Html)).unwrap();
    let turns = mouse(&fixture, "mouseWheel");
    let total: f64 = turns
        .iter()
        .filter_map(|turn| turn["deltaY"].as_f64())
        .sum();
    assert_eq!(total, 2400.0);
    assert!(turns.len() < 200, "{} calls", turns.len());
}

#[test]
fn a_question_waits_for_every_command_before_it() {
    let (fixture, sessions, id) = ready();
    fixture.page(
        "https://example.com/item",
        Page::new("Item").html("<p>one item</p>"),
    );
    sessions.send(id, Command::Navigate("https://example.com/item".into()));
    sessions.send(id, Command::Click { x: 1.0, y: 1.0 });
    sessions.send(id, Command::Type("a".into()));
    sessions.send(id, Command::Key("Enter".into()));
    sessions.send(id, Command::Scroll { dx: 0.0, dy: 5.0 });
    let html = block_on(sessions.request(id, Request::Html)).unwrap();
    assert_eq!(html, Reply::Html("<p>one item</p>".into()));
    assert_eq!(mouse(&fixture, "mouseReleased").len(), 1);
    assert_eq!(mouse(&fixture, "mouseWheel").len(), 1);
    assert_eq!(fixture.calls_to("Input.insertText").len(), 1);
    assert_eq!(fixture.calls_to("Input.dispatchKeyEvent").len(), 2);

    // A load that fails has said so by the time the question after it is answered.
    sessions.send(id, Command::Navigate("nowhere.invalid".into()));
    sessions.send(id, Command::Scroll { dx: 0.0, dy: 5.0 });
    block_on(sessions.request(id, Request::Html)).unwrap();
    assert!(log_has(&sessions, id, LogKind::Error, "did not load"));
}

#[test]
fn input_the_page_never_took_is_an_error_before_the_next_answer() {
    let (fixture, sessions, id) = ready();
    fixture.leave_unanswered(&["Input.dispatchMouseEvent"]);
    sessions.send(id, Command::Click { x: 1.0, y: 1.0 });
    sessions.send(id, Command::Type("late".into()));
    block_on(sessions.request(id, Request::Html)).unwrap();
    assert!(log_has(
        &sessions,
        id,
        LogKind::Error,
        "did not answer in time"
    ));
    assert!(log_has(&sessions, id, LogKind::Error, "One click or key"));
    // It was meant for the page as it looked then.
    assert!(fixture.calls_to("Input.insertText").is_empty());
}

#[test]
fn whoever_waits_for_a_command_hears_when_it_is_left_out() {
    let (fixture, sessions, id) = ready();
    fixture.page("https://example.com/next", Page::new("Next"));
    fixture.leave_unanswered(&["Input.dispatchMouseEvent", "Page.navigate"]);
    let slow = sessions.run(id, Command::Navigate("https://example.com/slow".into()));
    until("the slow load", || {
        fixture.calls_to("Page.navigate").len() == 1
    });
    let click = sessions.run(id, Command::Click { x: 1.0, y: 1.0 });
    let key = sessions.run(id, Command::Key("a".into()));
    until("the click", || !mouse(&fixture, "mousePressed").is_empty());
    fixture.leave_unanswered(&["Input.dispatchMouseEvent"]);
    let next = sessions.run(id, Command::Navigate("https://example.com/next".into()));
    for left_out in [block_on(slow), block_on(click), block_on(key)] {
        let error = left_out.unwrap_err().to_string();
        assert!(error.contains("left out"), "{error}");
    }
    block_on(next).unwrap();
    assert_eq!(sessions.get(id).unwrap().title, "Next");
    // Nothing is loading, and that is no failure.
    block_on(sessions.run(id, Command::Stop)).unwrap();
}

#[test]
fn pictures_go_on_while_the_page_does_not_say_where_it_is() {
    let (fixture, sessions, id) = ready();
    until("a picture", || sessions.frame(id).is_some());
    fixture.leave_unanswered(&["Runtime.evaluate"]);
    until("the page to count as busy", || {
        sessions.get(id).unwrap().busy
    });
    // Long enough to have waited on the page if the two were tied together.
    let before = sessions.frame(id).unwrap().seq;
    thread::sleep(Duration::from_millis(700));
    assert!(sessions.frame(id).unwrap().seq >= before + 3);

    fixture.leave_unanswered(&[]);
    until("the page to answer again", || {
        !sessions.get(id).unwrap().busy
    });
}

#[test]
fn a_page_that_sends_no_picture_is_asked_for_one() {
    let (fixture, sessions, id) = ready();
    until("a picture", || sessions.frame(id).is_some());
    fixture.hold_screencast(true);
    thread::sleep(Duration::from_millis(100));
    let before = sessions.frame(id).unwrap().seq;
    sessions.send(id, Command::Navigate("https://example.com/".into()));
    until("the picture of the new page", || {
        sessions.frame(id).unwrap().seq > before
    });
    assert_eq!(fixture.calls_to("Page.captureScreenshot").len(), 1);
    // One is enough: nothing has happened since.
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(fixture.calls_to("Page.captureScreenshot").len(), 1);
}
