//! Pictures of the window for design review, built only with the `shots` feature.
//!
//! ```sh
//! cargo build -p orb_app --features shots
//! SPIDER_ORB_SHOTS=/some/folder target/debug/spider-orb -NSAppSleepDisabled YES
//! ```
//!
//! The run walks the window through its states against an in-process
//! `orb_fixture`, saves one PNG for each, and quits. The pictures come from the
//! app's own renderer, so nothing has to record the screen and no window is shown.
//! A run never reads or writes the keychain and never talks to the real service.
//!
//! Two more variables shape a run: `SPIDER_ORB_SHOTS_SIZE=1280x820` sets the window
//! size and `SPIDER_ORB_SHOTS_THEME=dark` the scheme. Files are named
//! `THEME-WIDTH-STATE.png`.
//!
//! The argument in the example is for macOS, which slows an app that shows no
//! window until its timers all but stop. Without it a run can take minutes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{AsyncWindowContext, Context, Entity, Size, WeakEntity, Window, px, size};
use gpui_component::WindowExt as _;
use image::{Rgb, RgbImage};
use orb_core::key::Source;
use orb_core::{Command, Request, SessionOptions, SessionState};
use orb_fixture::{Fixture, Page};

use crate::app::OrbApp;
use crate::input_map;
use crate::panel::PanelTab;
use crate::workspace::Workspace;

const DIR_ENV: &str = "SPIDER_ORB_SHOTS";
const SIZE_ENV: &str = "SPIDER_ORB_SHOTS_SIZE";
const THEME_ENV: &str = "SPIDER_ORB_SHOTS_THEME";
/// An address to load on the real service, with the key from `SPIDER_API_KEY`. The run
/// then saves one picture, `live`, and uses credits. It is how a change to the window
/// is checked against the service where the screen cannot be captured.
const LIVE_ENV: &str = "SPIDER_ORB_SHOTS_LIVE";

/// The page the pictured session is on.
const HOME: &str = "https://example.com/";
const DOCS: &str = "https://example.net/docs";
const HOME_HTML: &str = "<!doctype html>\n<html lang=\"en\">\n  <head>\n    <meta charset=\"utf-8\">\n    \
<title>Example Domain</title>\n  </head>\n  <body>\n    <h1>Example Domain</h1>\n    \
<p>This domain is for use in documentation examples.</p>\n    \
<p><a href=\"https://example.org/\">Learn more</a></p>\n  </body>\n</html>\n";

/// What one run pictures.
#[derive(Clone)]
pub struct Plan {
    dir: PathBuf,
    pub dark: bool,
    pub window: Size<gpui::Pixels>,
}

impl Plan {
    /// The plan the environment asks for, when it asks for pictures at all.
    pub fn from_env() -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os(DIR_ENV)?);
        let window = std::env::var(SIZE_ENV)
            .ok()
            .and_then(|text| {
                let (width, height) = text.split_once('x')?;
                Some(size(
                    px(width.parse::<f32>().ok()?),
                    px(height.parse::<f32>().ok()?),
                ))
            })
            .unwrap_or(size(px(1280.), px(820.)));
        Some(Self {
            dir,
            dark: std::env::var(THEME_ENV).is_ok_and(|theme| theme == "dark"),
            window,
        })
    }

    fn file(&self, state: &str) -> PathBuf {
        let theme = if self.dark { "dark" } else { "light" };
        let width = f32::from(self.window.width) as u32;
        self.dir.join(format!("{theme}-{width}-{state}.png"))
    }
}

fn block(card: &mut RgbImage, x: u32, y: u32, width: u32, height: u32, colour: [u8; 3]) {
    for row in y..(y + height).min(card.height()) {
        for column in x..(x + width).min(card.width()) {
            card.put_pixel(column, row, Rgb(colour));
        }
    }
}

/// A stand-in page of the size the window asked for: a bar across the top, a
/// heading with a few lines under it, a picture, rows of cards and a footer, drawn
/// as plain blocks. It has an outline, so a picture of the window shows where the
/// page ends.
fn test_card(width: u32, height: u32) -> Vec<u8> {
    const INK: [u8; 3] = [17, 24, 39];
    const LINE: [u8; 3] = [156, 163, 175];
    const PALE: [u8; 3] = [229, 231, 235];
    const BAND: [u8; 3] = [243, 244, 246];
    const GREEN: [u8; 3] = [22, 131, 62];
    const WHITE: [u8; 3] = [255, 255, 255];
    let (width, height) = (width.max(960), height.max(480));
    let mut card = RgbImage::from_pixel(width, height, Rgb(WHITE));
    let card = &mut card;
    let (left, right) = (96, width - 96);

    // The bar across the top: a mark, a name and three links.
    block(card, 0, 0, width, 64, BAND);
    block(card, 0, 64, width, 1, PALE);
    block(card, left, 20, 24, 24, INK);
    block(card, left + 36, 26, 96, 12, INK);
    for link in 0..3 {
        block(card, right - 72 - link * 104, 27, 72, 10, LINE);
    }

    // A heading, three lines of text and two buttons.
    block(card, left, 136, 440, 34, INK);
    block(card, left, 184, 300, 34, INK);
    for (line, length) in [520, 560, 380].into_iter().enumerate() {
        block(card, left, 252 + line as u32 * 26, length, 11, LINE);
    }
    block(card, left, 352, 148, 44, GREEN);
    block(card, left + 168, 352, 148, 44, PALE);

    // A picture, as a pale box with a horizon and a sun.
    block(card, right - 440, 128, 440, 276, PALE);
    block(card, right - 440, 316, 440, 88, LINE);
    block(card, right - 120, 172, 56, 56, WHITE);

    // Rows of three cards, for as far as the page goes.
    let gap = 28;
    let each = (right - left - 2 * gap) / 3;
    let mut top = 472;
    while top + 208 + 100 < height {
        for at in 0..3 {
            let x = left + at * (each + gap);
            block(card, x, top, each, 208, PALE);
            block(card, x + 1, top + 1, each - 2, 206, WHITE);
            block(card, x + 24, top + 28, 40, 40, BAND);
            block(card, x + 24, top + 92, 180, 14, INK);
            block(card, x + 24, top + 124, each - 48, 10, LINE);
            block(card, x + 24, top + 148, each - 104, 10, LINE);
        }
        top += 208 + gap;
    }

    // The footer, and the outline.
    block(card, 0, height - 64, width, 64, BAND);
    block(card, left, height - 36, 200, 10, LINE);
    block(card, 0, 0, width, 1, LINE);
    block(card, 0, height - 1, width, 1, LINE);
    block(card, 0, 0, 1, height, LINE);
    block(card, width - 1, 0, 1, height, LINE);

    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&*card)
        .expect("a JPEG of the test card");
    jpeg
}

async fn pause(cx: &AsyncWindowContext, millis: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(millis))
        .await;
}

/// Lay the window out and draw it once. A window that is not on screen is sent no
/// frames of its own, so the run draws each one.
fn draw(cx: &mut AsyncWindowContext) {
    let _ = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// Draw frames for this long, so that what moves comes to rest: a sheet sliding
/// in, the line under the selected tab.
async fn settle(cx: &mut AsyncWindowContext, millis: u64) {
    for _ in 0..millis / 16 {
        draw(cx);
        pause(cx, 16).await;
    }
}

/// Draw the window as it stands and save the frame, at one pixel for each point.
async fn shoot(plan: &Plan, state: &str, cx: &mut AsyncWindowContext) {
    settle(cx, 640).await;
    let frame = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.render_to_image()
    });
    let frame = match frame {
        Ok(Ok(frame)) => frame,
        Ok(Err(error)) => return eprintln!("could not render {state}: {error:#}"),
        Err(error) => return eprintln!("the window is gone: {error:#}"),
    };
    let (width, height) = (
        f32::from(plan.window.width) as u32,
        f32::from(plan.window.height) as u32,
    );
    let frame = if frame.width() > width {
        image::imageops::resize(&frame, width, height, image::imageops::FilterType::Lanczos3)
    } else {
        frame
    };
    let file = plan.file(state);
    match frame.save(&file) {
        Ok(()) => eprintln!("saved {}", file.display()),
        Err(error) => eprintln!("could not save {}: {error}", file.display()),
    }
}

/// Wait until the session view says `done`, for at most `seconds`.
async fn until(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
    seconds: u64,
    what: &str,
    done: impl Fn(&Workspace) -> bool,
) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(seconds) {
        draw(cx);
        if workspace.read_with(cx, |workspace, _| done(workspace)) {
            return;
        }
        pause(cx, 33).await;
    }
    let seen = workspace.read_with(cx, |workspace, _| {
        let state = workspace.current().map(|session| session.state);
        let shown = workspace
            .picture
            .as_ref()
            .map(|picture| (picture.width, picture.height));
        format!(
            "state {state:?}, picture {shown:?}, wanted {:?}",
            wanted(workspace)
        )
    });
    eprintln!("gave up waiting for {what}: {seen}");
}

fn ready(workspace: &Workspace) -> bool {
    workspace
        .current()
        .is_some_and(|session| session.state == SessionState::Ready)
        && workspace.picture.is_some()
}

/// The page size the view asks a session for, once its area is laid out.
fn wanted(workspace: &Workspace) -> Option<(u32, u32)> {
    workspace.picture_area.get().and_then(input_map::page_size)
}

/// Ready, and showing a picture of the size the view asked for.
fn filled(workspace: &Workspace) -> bool {
    let shown = workspace
        .picture
        .as_ref()
        .map(|picture| (picture.width, picture.height));
    ready(workspace) && shown.is_some() && shown == wanted(workspace)
}

fn failed(workspace: &Workspace) -> bool {
    workspace
        .current()
        .is_some_and(|session| matches!(session.state, SessionState::Failed(_)))
}

fn on(url: &str) -> SessionOptions {
    SessionOptions {
        url: Some(url.to_owned()),
        ..SessionOptions::default()
    }
}

/// Do something in the session view, as a click or a menu command would.
fn act(
    workspace: &Entity<Workspace>,
    cx: &mut AsyncWindowContext,
    run: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
) {
    let _ = workspace.update_in(cx, run);
}

/// One session on the real service: open the address, wait for a picture that fills
/// the area, save it, and close the session.
async fn live(app: WeakEntity<OrbApp>, plan: &Plan, url: &str, cx: &mut AsyncWindowContext) {
    let Some(api_key) = std::env::var(orb_core::key::ENV)
        .ok()
        .and_then(|key| orb_core::key::clean(&key))
    else {
        return eprintln!("set {} for a live picture", orb_core::key::ENV);
    };
    let opened = app.update_in(cx, |app, window, cx| {
        app.open_workspace(api_key, Source::Environment, window, cx);
        app.workspace.clone()
    });
    let Ok(Some(workspace)) = opened else {
        return eprintln!("the session view did not open");
    };
    act(&workspace, cx, |workspace, window, cx| {
        workspace.open(on(url), window, cx);
    });
    until(
        &workspace,
        cx,
        60,
        "a live picture that fills the area",
        filled,
    )
    .await;
    shoot(plan, "live", cx).await;
    act(&workspace, cx, |workspace, window, cx| {
        if let Some(id) = workspace.selected {
            workspace.remove(id, window, cx);
        }
    });
    settle(cx, 1500).await;
    workspace.read_with(cx, |workspace, _| workspace.close_all());
    let _ = cx.update(|_, cx| cx.quit());
}

/// Walk the window through its states. Returns once every picture is saved.
pub async fn run(app: WeakEntity<OrbApp>, plan: Plan, cx: &mut AsyncWindowContext) {
    if let Err(error) = std::fs::create_dir_all(&plan.dir) {
        return eprintln!("could not make {}: {error}", plan.dir.display());
    }
    if let Ok(url) = std::env::var(LIVE_ENV) {
        return live(app, &plan, &url, cx).await;
    }
    let fixture = Fixture::start();
    fixture.set_picture(&test_card(1280, 800));
    fixture.page(HOME, Page::new("Example Domain").html(HOME_HTML));
    fixture.page("https://example.org/", Page::new("Example Organisation"));
    fixture.page(DOCS, Page::new("Documentation"));
    fixture.set_credits_used(1.5);

    // The first run, before there is a key.
    shoot(&plan, "start", cx).await;

    // The session view, on the fixture and its key.
    let opened = app.update_in(cx, |app, window, cx| {
        app.server_url = Some(fixture.url());
        app.open_workspace(fixture.key().to_owned(), Source::Keychain, window, cx);
        app.workspace.clone()
    });
    let Ok(Some(workspace)) = opened else {
        return eprintln!("the session view did not open");
    };
    shoot(&plan, "no-session", cx).await;

    // A session, from the moment it is asked for to its first picture. The fixture
    // holds its answers back for that one, which is then put away.
    fixture.stall(true);
    act(&workspace, cx, |workspace, window, cx| {
        workspace.open(on(HOME), window, cx);
    });
    shoot(&plan, "connecting", cx).await;
    act(&workspace, cx, |workspace, window, cx| {
        if let Some(id) = workspace.selected {
            workspace.remove(id, window, cx);
        }
    });
    fixture.stall(false);
    act(&workspace, cx, |workspace, window, cx| {
        workspace.open(on(HOME), window, cx);
    });
    until(&workspace, cx, 30, "the first picture", ready).await;
    // The view asks for a page the shape of its area. Draw the card at that size.
    if let Some((width, height)) = workspace.read_with(cx, |workspace, _| wanted(workspace)) {
        fixture.set_picture(&test_card(width, height));
    }
    until(&workspace, cx, 20, "a picture that fills the area", filled).await;

    // Go somewhere and come back, so there is something to read under "Activity".
    for (url, title) in [(DOCS, "Documentation"), (HOME, "Example Domain")] {
        act(&workspace, cx, |workspace, _, _| {
            workspace.send(Command::Navigate(url.to_owned()));
        });
        until(&workspace, cx, 20, title, |workspace| {
            workspace
                .current()
                .is_some_and(|session| session.title == title)
                && filled(workspace)
        })
        .await;
    }
    // The service says what a session has used a little after it opens.
    until(&workspace, cx, 15, "the credits used", |workspace| {
        workspace
            .current()
            .is_some_and(|session| session.credits_used.is_some_and(|used| used > 0.))
    })
    .await;
    shoot(&plan, "ready", cx).await;

    // The side panel hidden, once the page has been resized to the room it gets.
    act(&workspace, cx, |workspace, _, cx| {
        workspace.toggle_panel(cx)
    });
    until(
        &workspace,
        cx,
        20,
        "a picture that fills the wider area",
        filled,
    )
    .await;
    shoot(&plan, "panel-hidden", cx).await;
    act(&workspace, cx, |workspace, _, cx| {
        workspace.toggle_panel(cx)
    });
    until(
        &workspace,
        cx,
        20,
        "a picture that fills the area again",
        filled,
    )
    .await;

    // The title bar when a new version is ready, then when it has to be downloaded.
    let version = orb_update::Version([0, 3, 0]);
    for (status, state) in [
        (
            orb_update::Status::Ready {
                version,
                notes: String::new(),
            },
            "update-ready",
        ),
        (
            orb_update::Status::Manual {
                version,
                why: "Move Spider Orb to Applications to update it.",
            },
            "update-manual",
        ),
    ] {
        let _ = app.update(cx, |app, cx| {
            app.update_preview = Some(status);
            cx.notify();
        });
        shoot(&plan, state, cx).await;
    }
    let _ = app.update(cx, |app, cx| {
        app.update_preview = None;
        cx.notify();
    });

    // The sheet of choices.
    act(&workspace, cx, |workspace, window, cx| {
        workspace.show_form(window, cx);
    });
    shoot(&plan, "new-session", cx).await;
    let _ = cx.update(|window, cx| window.close_sheet(cx));
    settle(cx, 640).await;

    // The tabs of the right panel. "Activity" is the one on show in "ready".
    act(&workspace, cx, |workspace, _, cx| {
        workspace.tab = PanelTab::Page;
        workspace.run_request(Request::Html, cx);
    });
    until(&workspace, cx, 10, "the HTML", |workspace| {
        workspace.page.has_result()
    })
    .await;
    shoot(&plan, "page", cx).await;
    act(&workspace, cx, |workspace, _, cx| {
        workspace.tab = PanelTab::Code;
        cx.notify();
    });
    shoot(&plan, "code", cx).await;
    act(&workspace, cx, |workspace, _, cx| {
        workspace.tab = PanelTab::LocalApi;
        workspace.set_local_api(true, cx);
    });
    shoot(&plan, "local-api", cx).await;
    act(&workspace, cx, |workspace, _, cx| {
        workspace.set_local_api(false, cx);
        workspace.tab = PanelTab::Activity;
        cx.notify();
    });

    // Three sessions in the rail, with the first one selected again.
    let first = workspace.read_with(cx, |workspace, _| workspace.selected);
    for url in ["https://example.org/", DOCS] {
        act(&workspace, cx, move |workspace, window, cx| {
            workspace.open(on(url), window, cx);
        });
        until(&workspace, cx, 30, "another session", filled).await;
    }
    if let Some(first) = first {
        act(&workspace, cx, move |workspace, window, cx| {
            workspace.select(first, window, cx);
        });
        until(&workspace, cx, 30, "the first session's picture", filled).await;
    }
    shoot(&plan, "sessions", cx).await;

    // A session the account could not pay for, then one whose key was refused.
    for (status, state) in [(402, "failed"), (401, "auth-failure")] {
        fixture.reject_with(Some(status));
        act(&workspace, cx, |workspace, window, cx| {
            workspace.open(on(HOME), window, cx);
        });
        until(&workspace, cx, 60, state, failed).await;
        shoot(&plan, state, cx).await;
        act(&workspace, cx, |workspace, window, cx| {
            workspace.close_selected(window, cx);
        });
    }
    fixture.reject_with(None);

    workspace.read_with(cx, |workspace, _| workspace.close_all());
    let _ = cx.update(|_, cx| cx.quit());
}
