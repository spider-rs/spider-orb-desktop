//! The desktop window.

mod address;
mod app;
mod input_map;
mod local_api;
mod new_session;
mod panel;
mod picture;
mod rail;
#[cfg(feature = "shots")]
mod shots;
mod snippet;
mod start;
mod theme;
mod toolbar;
mod viewer;
mod words;
mod workspace;

use gpui::{
    App, AppContext as _, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions,
    WindowBounds, WindowOptions, actions, px, size,
};
use gpui_component::{Root, TitleBar};
use orb_core::key;

use crate::app::{Launch, OrbApp};
use crate::words::APP_NAME;

actions!(
    orb,
    [
        About,
        PageTab,
        ChangeKey,
        CloseSession,
        FocusAddress,
        NewSession,
        Quit,
        Reload
    ]
);

/// For tests: the WebSocket address of a stand-in for the browser service, such as
/// the one `orb_fixture` serves. When it is unset or empty the app talks to the
/// public service, which is what a person wants.
const SERVER_ENV: &str = "SPIDER_ORB_SERVER";

const HELP: &str = "\
Spider Orb opens a window on Spider's remote browser.

Usage: spider-orb [--version] [--help]

The API key is read from SPIDER_API_KEY, else from the system keychain.";

/// The value of `SPIDER_ORB_SERVER` as a server address, when it holds one.
fn server_url(value: Option<String>) -> Option<String> {
    let value = value?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new(APP_NAME).items([
            MenuItem::action(format!("About {APP_NAME}"), About),
            MenuItem::separator(),
            MenuItem::action("Change API key", ChangeKey),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {APP_NAME}"), Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New session", NewSession),
            MenuItem::action("Close session", CloseSession),
            MenuItem::separator(),
            MenuItem::action("Focus address", FocusAddress),
        ]),
        Menu::new("View").items([MenuItem::action("Reload", Reload)]),
    ]
}

/// The app's shortcuts: with the command key on a Mac, the control key elsewhere.
/// In order: quit, new session, close session, focus address, reload.
#[cfg(target_os = "macos")]
pub const SHORTCUTS: [&str; 5] = ["cmd-q", "cmd-n", "cmd-w", "cmd-l", "cmd-r"];
#[cfg(not(target_os = "macos"))]
pub const SHORTCUTS: [&str; 5] = ["ctrl-q", "ctrl-n", "ctrl-w", "ctrl-l", "ctrl-r"];

/// The keys that work anywhere in the window.
pub fn bind_keys(cx: &mut App) {
    let [quit, new_session, close_session, focus_address, reload] = SHORTCUTS;
    cx.bind_keys([
        KeyBinding::new(quit, Quit, None),
        KeyBinding::new(new_session, NewSession, None),
        KeyBinding::new(close_session, CloseSession, None),
        KeyBinding::new(focus_address, FocusAddress, None),
        KeyBinding::new(reload, Reload, None),
        // The window moves its own focus with Tab. On the picture the key goes to
        // the page, and Shift-Tab is left as the way back out.
        KeyBinding::new("tab", PageTab, Some(viewer::PICTURE)),
    ]);
}

fn open_window(launch: Launch, cx: &mut App) {
    // A run that takes pictures names its own size and scheme, and shows no window.
    #[cfg(feature = "shots")]
    let (window_size, dark, hidden) = match &launch.shots {
        Some(plan) => (plan.window, Some(plan.dark), true),
        None => (size(px(1320.), px(840.)), None, false),
    };
    #[cfg(not(feature = "shots"))]
    let (window_size, dark, hidden) = (size(px(1320.), px(840.)), None, false);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            window_size,
            cx,
        ))),
        show: !hidden,
        focus: !hidden,
        window_min_size: Some(size(px(940.), px(560.))),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    let opened = cx.open_window(options, move |window, cx| {
        theme::apply(dark, window, cx);
        window
            .observe_window_appearance(move |window, cx| theme::apply(dark, window, cx))
            .detach();
        let view = cx.new(|cx| OrbApp::new(launch, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            eprintln!("Could not open the window: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

fn main() {
    // A run that takes pictures is started with settings for the system on its
    // command line, not with options for the app.
    #[cfg(feature = "shots")]
    let plan = shots::Plan::from_env();
    #[cfg(feature = "shots")]
    let taking_pictures = plan.is_some();
    #[cfg(not(feature = "shots"))]
    let taking_pictures = false;

    match std::env::args().nth(1).as_deref() {
        None => {}
        Some(_) if taking_pictures => {}
        Some("--version" | "-V") => {
            println!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            return;
        }
        Some(other) => {
            eprintln!("Unknown option: {other}\n\n{HELP}");
            std::process::exit(2);
        }
    }
    #[cfg(feature = "shots")]
    let launch = match plan {
        // Pictures are taken with no key from this computer and no real service.
        Some(plan) => Launch {
            key: None,
            server_url: None,
            shots: Some(plan),
        },
        None => Launch {
            key: key::load(),
            server_url: server_url(std::env::var(SERVER_ENV).ok()),
            shots: None,
        },
    };
    #[cfg(not(feature = "shots"))]
    let launch = Launch {
        key: key::load(),
        server_url: server_url(std::env::var(SERVER_ENV).ok()),
    };
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_component::init(cx);
            // The session view closes every session when the app quits, whichever
            // way it quits.
            cx.on_action(|_: &Quit, cx| cx.quit());
            bind_keys(cx);
            cx.set_menus(menus());
            open_window(launch, cx);
            // A run that takes pictures stays out of the way of whoever is at the
            // computer.
            if !taking_pictures {
                cx.activate(true);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_server_is_used_only_when_it_is_named() {
        assert_eq!(server_url(None), None);
        assert_eq!(server_url(Some("  ".into())), None);
        assert_eq!(
            server_url(Some(" ws://127.0.0.1:9000 ".into())).as_deref(),
            Some("ws://127.0.0.1:9000")
        );
    }

    #[test]
    fn the_menus_are_the_app_s_file_and_view() {
        let names: Vec<String> = menus().iter().map(|menu| menu.name.to_string()).collect();
        assert_eq!(names, [APP_NAME, "File", "View"]);
    }
}
