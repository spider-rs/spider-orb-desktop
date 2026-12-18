//! The session view in a test window, working sessions on `orb_fixture`.
//!
//! The core does its work on threads of its own, so these tests wait in real time
//! for what they ask of it, and let the window catch up between looks.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use orb_core::key::Source;
use orb_core::{Command, Config, SessionOptions, SessionState, Sessions};
use orb_fixture::{Fixture, Page};
use serde_json::Value;

use super::*;

const HOME: &str = "https://example.com/";
const KEY_EVENT: &str = "Input.dispatchKeyEvent";
const RESIZE: &str = "Emulation.setDeviceMetricsOverride";

/// The session view in a test window, on the fixture and its key.
fn view<'a>(
    fixture: &Fixture,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    fixture.page(HOME, Page::new("Example Domain"));
    // The core wakes the view from its own threads.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::bind_keys(cx);
    });
    let mut config = Config::new(fixture.key());
    config.server_url = Some(fixture.url());
    let sessions = Sessions::new(config).expect("the core starts");
    let made: Rc<RefCell<Option<Entity<Workspace>>>> = Rc::default();
    let keep = made.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(sessions, Source::Keychain, window, cx));
        *keep.borrow_mut() = Some(workspace.clone());
        Root::new(workspace, window, cx)
    });
    let workspace = made.borrow_mut().take().expect("the window built its view");
    (workspace, cx)
}

/// Lay the window out and paint it, as a frame would.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

/// Wait for something the core's threads have to do first.
fn wait(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let started = Instant::now();
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "gave up waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Open a session on the home page and wait for its first picture to be on show.
fn open_home(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        let options = SessionOptions {
            url: Some(HOME.to_owned()),
            ..SessionOptions::default()
        };
        workspace.open(options, window, cx);
    });
    wait(cx, "the first picture", |cx| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .current()
                .is_some_and(|session| session.state == SessionState::Ready)
                && workspace.picture.is_some()
                && workspace.picture_area.get().is_some()
        })
    });
}

/// The keys the fixture was sent as key presses, oldest first.
fn keys_pressed(fixture: &Fixture) -> Vec<String> {
    fixture
        .calls_to(KEY_EVENT)
        .iter()
        .filter(|call| call.get("type").and_then(Value::as_str) != Some("keyUp"))
        .filter_map(|call| call.get("key").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

#[gpui::test]
fn tab_and_escape_on_the_picture_go_to_the_page(cx: &mut TestAppContext) {
    let fixture = Fixture::start();
    let (workspace, cx) = view(&fixture, cx);
    open_home(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.picture_focus.focus(window, cx);
    });
    draw(cx);
    fixture.clear_calls();

    // The window would use Tab to move its own focus, and Escape to close things.
    // With the picture focused, both belong to the page.
    cx.simulate_keystrokes("tab");
    cx.simulate_keystrokes("escape");
    wait(cx, "the two keys to reach the page", |_| {
        let keys = keys_pressed(&fixture);
        keys.iter().any(|key| key == "Tab") && keys.iter().any(|key| key == "Escape")
    });
    workspace.update_in(cx, |workspace, window, _| {
        assert!(
            workspace.picture_focus.is_focused(window),
            "Tab moved the focus off the picture"
        );
    });

    // Shift-Tab is the way back out to the rest of the window.
    cx.simulate_keystrokes("shift-tab");
    draw(cx);
    workspace.update_in(cx, |workspace, window, _| {
        assert!(!workspace.picture_focus.is_focused(window));
    });
    workspace.read_with(cx, |workspace, _| workspace.close_all());
}

#[gpui::test]
fn the_new_session_sheet_opens_with_its_first_field_focused(cx: &mut TestAppContext) {
    let fixture = Fixture::start();
    let (workspace, cx) = view(&fixture, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.show_form(window, cx);
    });
    draw(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.form.read(cx).first_field_is_focused(window, cx));
    });

    // What is typed goes into that field, and Enter opens the session on it.
    cx.simulate_input("example.com");
    cx.simulate_keystrokes("enter");
    wait(cx, "the session to be asked for", |cx| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .current()
                .and_then(|session| session.options.url)
                .is_some_and(|url| url.contains("example.com"))
        })
    });
    workspace.read_with(cx, |workspace, _| workspace.close_all());
}

#[gpui::test]
fn the_activity_log_stays_on_its_newest_line(cx: &mut TestAppContext) {
    let fixture = Fixture::start();
    let other = "https://example.org/";
    fixture.page(other, Page::new("Example Organisation"));
    let (workspace, cx) = view(&fixture, cx);
    open_home(&workspace, cx);

    // Enough loads to write more lines than the panel is tall.
    let id = workspace
        .read_with(cx, |workspace, _| workspace.selected)
        .expect("a session is selected");
    let sessions = workspace.read_with(cx, |workspace, _| workspace.sessions.clone());
    for round in 0..40 {
        let url = if round % 2 == 0 { other } else { HOME };
        sessions.send(id, Command::Navigate(url.to_owned()));
        let lines = sessions.log(id).len();
        wait(cx, "a load to be written down", |_| {
            sessions.log(id).len() >= lines + 2
        });
    }
    draw(cx);
    draw(cx);
    workspace.read_with(cx, |workspace, _| {
        let hidden = workspace.log_scroll.max_offset();
        let moved = workspace.log_scroll.offset();
        assert!(hidden.y > px(0.), "the log is not taller than the panel");
        assert!(
            (moved.y + hidden.y).abs() < px(1.),
            "the log is {moved:?} into {hidden:?}, not at its end"
        );
    });
    workspace.read_with(cx, |workspace, _| workspace.close_all());
}

#[gpui::test]
fn the_page_is_sized_to_fill_the_picture_area(cx: &mut TestAppContext) {
    let fixture = Fixture::start();
    let (workspace, cx) = view(&fixture, cx);
    open_home(&workspace, cx);
    let wanted = workspace
        .read_with(cx, |workspace, _| {
            workspace.picture_area.get().and_then(input_map::page_size)
        })
        .expect("the area is laid out");

    // The view waits for the area to hold still, then asks for that size.
    let sizes = || -> Vec<(Option<u64>, Option<u64>)> {
        let side = |call: &Value, name: &str| call.get(name).and_then(Value::as_u64);
        fixture
            .calls_to(RESIZE)
            .iter()
            .map(|call| (side(call, "width"), side(call, "height")))
            .collect()
    };
    let wanted = (Some(u64::from(wanted.0)), Some(u64::from(wanted.1)));
    wait(cx, "the page to be resized", |cx| {
        cx.executor().advance_clock(RESIZE_PAUSE * 2);
        sizes().last() == Some(&wanted)
    });

    // And asks once: a view that is drawn again does not ask again.
    let asked = sizes().len();
    for _ in 0..5 {
        draw(cx);
        cx.executor().advance_clock(RESIZE_PAUSE * 2);
    }
    draw(cx);
    assert_eq!(sizes().len(), asked);
    workspace.read_with(cx, |workspace, _| workspace.close_all());
}
