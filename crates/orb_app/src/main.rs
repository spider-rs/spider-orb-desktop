//! The desktop window.

// A release build on Windows opens no console window beside the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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
mod update;
mod viewer;
mod words;
mod workspace;

use gpui::{
    App, AppContext as _, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions,
    WindowBounds, WindowOptions, actions, px, size,
};
use gpui_component::{Root, TitleBar};
use orb_api::stdio;
use orb_core::{Config, Sessions, key, server};

use crate::app::{Launch, OrbApp};
use crate::words::APP_NAME;

actions!(
    orb,
    [
        About,
        CheckForUpdates,
        PageTab,
        ChangeKey,
        CloseSession,
        FocusAddress,
        NewSession,
        Quit,
        Reload
    ]
);

const HELP: &str = "\
Spider Orb opens a window on Spider's remote browser.

Usage: spider-orb              Open the window
       spider-orb mcp          Serve an AI agent over stdin and stdout (MCP)
       spider-orb key set      Store the API key given on stdin
       spider-orb key clear    Remove the stored API key
       spider-orb [--version] [--help]

The API key is read from SPIDER_API_KEY, else from the system keychain.
The app checks GitHub for a new version every few hours. SPIDER_ORB_UPDATES=off
turns that off.";

/// Store the key that comes in on stdin, so that it is never on a command line.
fn set_key() -> Result<(), String> {
    let mut pasted = String::new();
    std::io::stdin()
        .read_line(&mut pasted)
        .map_err(|error| format!("Could not read the key: {error}"))?;
    key::save(&pasted).map_err(|error| error.to_string())
}

/// Serve an agent that started this program, until it hangs up.
fn serve_agent() -> Result<(), String> {
    let here = || {
        let (api_key, source) = key::load().ok_or_else(|| {
            format!(
                "There is no Spider API key yet. Open Spider Orb and paste one, or set {}.",
                key::ENV
            )
        })?;
        let mut config = Config::new(api_key);
        config.server_url = server::from_env(Some(source));
        Sessions::new(config).map_err(|error| format!("Could not start: {error}"))
    };
    // The window runs on its own key. An agent that was given one keeps to that, or its
    // sessions would be charged to another account.
    let given = std::env::var(key::ENV).is_ok_and(|key| key::clean(&key).is_some());
    let window = || (!given).then(key::window).flatten();
    stdio::run(here, window).map_err(|error| format!("Could not go on: {error}"))
}

/// End a run that opens no window.
fn finish(result: Result<(), String>) -> ! {
    if let Err(error) = &result {
        eprintln!("{error}");
    }
    std::process::exit(i32::from(result.is_err()));
}

/// Check for new versions, and put a ready one in place when the app quits.
fn start_updates(cx: &mut App) {
    if std::env::var("SPIDER_ORB_UPDATES").is_ok_and(|value| value == "off") {
        return;
    }
    let Some(options) = orb_update::Options::for_app(env!("CARGO_PKG_VERSION")) else {
        return;
    };
    let updater = orb_update::Updater::start(options);
    let on_quit = updater.clone();
    cx.on_app_quit(move |_| {
        on_quit.install_on_quit();
        async {}
    })
    .detach();
    cx.set_global(update::AppUpdater(updater));
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new(APP_NAME).items([
            MenuItem::action(format!("About {APP_NAME}"), About),
            MenuItem::action("Check for updates", CheckForUpdates),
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
        Some("mcp") => finish(serve_agent()),
        Some("key") => match std::env::args().nth(2).as_deref() {
            Some("set") => finish(set_key()),
            Some("clear") => finish(key::clear().map_err(|error| error.to_string())),
            _ => finish(Err(format!("Say what to do with the key.\n\n{HELP}"))),
        },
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
        None => {
            let key = key::load();
            Launch {
                server_url: server::from_env(key.as_ref().map(|(_, source)| *source)),
                key,
                shots: None,
            }
        }
    };
    #[cfg(not(feature = "shots"))]
    let launch = {
        let key = key::load();
        Launch {
            server_url: server::from_env(key.as_ref().map(|(_, source)| *source)),
            key,
        }
    };
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_component::init(cx);
            if !taking_pictures {
                start_updates(cx);
            }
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
    fn the_menus_are_the_app_s_file_and_view() {
        let names: Vec<String> = menus().iter().map(|menu| menu.name.to_string()).collect();
        assert_eq!(menus()[0].items.len(), 6);
        assert_eq!(names, [APP_NAME, "File", "View"]);
    }
}
