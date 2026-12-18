//! The window's root: the title bar, and under it the start view or the session view.

use gpui::{
    Action, AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use gpui_component::link::Link;
use gpui_component::{ActiveTheme as _, TitleBar, WindowExt as _, h_flex, v_flex};
use orb_core::key::Source;
use orb_core::{Config, Sessions, links};

use crate::start::{StartEvent, StartView};
use crate::update;
use crate::words::APP_NAME;
use crate::workspace::{Workspace, WorkspaceEvent};

/// What the app starts with.
pub struct Launch {
    /// The key and where it came from, when the person has given one.
    pub key: Option<(String, Source)>,
    /// Another address for the browser service. Only tests set one.
    pub server_url: Option<String>,
    /// The pictures to take of the window, in a build made for that.
    #[cfg(feature = "shots")]
    pub shots: Option<crate::shots::Plan>,
}

pub struct OrbApp {
    pub(crate) server_url: Option<String>,
    key_source: Option<Source>,
    pub(crate) workspace: Option<Entity<Workspace>>,
    /// Shown over the session view while it is there: on first run, and while the
    /// person changes their key.
    start: Option<Entity<StartView>>,
    _workspace_events: Option<Subscription>,
    _start_events: Option<Subscription>,
    updater: Option<orb_update::Updater>,
    /// The person asked for a check, so each step of it is shown.
    asked_for_update: bool,
    /// A status to draw in the title bar in place of the updater's, for pictures.
    #[cfg(feature = "shots")]
    pub update_preview: Option<orb_update::Status>,
    _update_changes: Option<gpui::Task<()>>,
}

/// Run `run` on the root view whenever the action `A` is chosen, from the menu or
/// by its key, wherever the keyboard focus is.
fn on_action<A: Action>(
    cx: &mut Context<OrbApp>,
    handle: AnyWindowHandle,
    run: impl Fn(&mut OrbApp, &mut Window, &mut Context<OrbApp>) + 'static,
) {
    let this = cx.weak_entity();
    let app: &mut App = cx;
    app.on_action(move |_: &A, cx: &mut App| {
        let _ = handle.update(cx, |_, window, cx| {
            let _ = this.update(cx, |this, cx| run(this, window, cx));
        });
    });
}

impl OrbApp {
    pub fn new(launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            server_url: launch.server_url,
            key_source: launch.key.as_ref().map(|(_, source)| *source),
            workspace: None,
            start: None,
            _workspace_events: None,
            _start_events: None,
            updater: update::updater(cx),
            asked_for_update: false,
            _update_changes: None,
            #[cfg(feature = "shots")]
            update_preview: None,
        };
        if let Some(updater) = this.updater.clone() {
            let mut changes = updater.changes();
            this._update_changes = Some(cx.spawn(async move |this, cx| {
                while changes.changed().await.is_ok() {
                    let settled = matches!(
                        updater.status(),
                        orb_update::Status::UpToDate | orb_update::Status::Failed(_)
                    );
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                    // What a check the person asked for came to stays a moment, then goes.
                    if settled {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(8))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.asked_for_update = false;
                            cx.notify();
                        });
                    }
                }
            }));
        }
        let handle = window.window_handle();
        on_action::<crate::About>(cx, handle, |this, window, cx| this.about(window, cx));
        on_action::<crate::CheckForUpdates>(cx, handle, |this, window, cx| {
            this.check_for_updates(window, cx);
        });
        on_action::<crate::ChangeKey>(cx, handle, |this, window, cx| {
            this.show_start(None, window, cx);
        });
        on_action::<crate::NewSession>(cx, handle, |this, window, cx| {
            this.in_workspace(cx, |workspace, cx| workspace.show_form(window, cx));
        });
        on_action::<crate::CloseSession>(cx, handle, |this, window, cx| {
            this.in_workspace(cx, |workspace, cx| workspace.close_selected(window, cx));
        });
        on_action::<crate::FocusAddress>(cx, handle, |this, window, cx| {
            this.in_workspace(cx, |workspace, cx| workspace.focus_address(window, cx));
        });
        on_action::<crate::Reload>(cx, handle, |this, _, cx| {
            this.in_workspace(cx, |workspace, _| workspace.reload());
        });
        match launch.key {
            Some((key, source)) => this.open_workspace(key, source, window, cx),
            None => this.show_start(None, window, cx),
        }
        #[cfg(feature = "shots")]
        if let Some(plan) = launch.shots {
            cx.spawn_in(window, async move |this, cx| {
                crate::shots::run(this, plan, cx).await;
            })
            .detach();
        }
        this
    }

    /// Run something on the session view, when it is the view on show.
    fn in_workspace(
        &mut self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Workspace, &mut Context<Workspace>),
    ) {
        if self.start.is_none()
            && let Some(workspace) = self.workspace.clone()
        {
            workspace.update(cx, run);
        }
    }

    fn show_start(
        &mut self,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let can_cancel = self.workspace.is_some();
        let in_environment = self.key_source == Some(Source::Environment);
        let start = cx.new(|cx| {
            let view = StartView::new(can_cancel, in_environment, window, cx);
            match error {
                Some(error) => view.with_error(error),
                None => view,
            }
        });
        self._start_events = Some(cx.subscribe_in(
            &start,
            window,
            |this, _, event: &StartEvent, window, cx| match event {
                StartEvent::Ready(key) => {
                    // A key typed here is the person's own, and never goes to a
                    // stand-in for the service.
                    this.server_url = None;
                    this.open_workspace(key.clone(), Source::Keychain, window, cx);
                }
                StartEvent::Cancelled => {
                    this.start = None;
                    cx.notify();
                }
            },
        ));
        self.start = Some(start);
        cx.notify();
    }

    /// Open the session view on a key. Sessions that ran on another key are closed.
    pub(crate) fn open_workspace(
        &mut self,
        key: String,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.workspace.take() {
            old.read(cx).close_all();
        }
        let mut config = Config::new(key);
        config.server_url.clone_from(&self.server_url);
        let sessions = match Sessions::new(config) {
            Ok(sessions) => sessions,
            Err(error) => {
                let error = format!("The app could not start its sessions: {error}");
                self.show_start(Some(error.into()), window, cx);
                return;
            }
        };
        let workspace = cx.new(|cx| Workspace::new(sessions, source, window, cx));
        self._workspace_events = Some(cx.subscribe_in(
            &workspace,
            window,
            |this, _, event: &WorkspaceEvent, window, cx| match event {
                WorkspaceEvent::ChangeKey => this.show_start(None, window, cx),
            },
        ));
        self.key_source = Some(source);
        self.workspace = Some(workspace);
        self.start = None;
        cx.notify();
    }

    fn check_for_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.updater {
            Some(updater) => {
                self.asked_for_update = true;
                updater.check_now();
                cx.notify();
            }
            // Turned off, or a run that has no updater.
            None => self.about(window, cx),
        }
    }

    /// The title bar's line about a new version, when there is something to say.
    fn update_line(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        #[cfg(feature = "shots")]
        if let Some(status) = &self.update_preview {
            return Some(update::title_line(status, |_, _| {}, cx));
        }
        let updater = self.updater.clone()?;
        let status = updater.status();
        if !update::worth_showing(&status, self.asked_for_update) {
            return None;
        }
        let this = cx.weak_entity();
        let restart = move |_: &mut Window, cx: &mut App| match updater.install_and_restart() {
            Ok(()) => cx.quit(),
            // The status says what went wrong. It is shown whoever started the check.
            Err(_) => {
                let _ = this.update(cx, |this, cx| {
                    this.asked_for_update = true;
                    cx.notify();
                });
            }
        };
        Some(update::title_line(&status, restart, cx))
    }

    fn about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updater = self.updater.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            dialog.title(format!("About {APP_NAME}")).child(
                v_flex()
                    .gap_2()
                    .child(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("A desktop window for Spider's remote browser."),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .text_sm()
                            .child(
                                Link::new("about-source")
                                    .href(links::SOURCE)
                                    .child("Source"),
                            )
                            .child(Link::new("about-docs").href(links::DOCS).child("Docs"))
                            .child(
                                Link::new("about-pricing")
                                    .href(links::PRICING)
                                    .child("Pricing"),
                            ),
                    )
                    .children(
                        updater
                            .as_ref()
                            .map(|updater| update::about_part(updater, cx)),
                    ),
            )
        });
    }
}

/// Stand-ins for the window's own buttons. The system draws the real ones over the
/// title bar, so a picture taken from the app's renderer has a gap where they sit.
#[cfg(all(feature = "shots", target_os = "macos"))]
fn window_buttons() -> Option<gpui::Div> {
    use gpui::{px, rgb};
    let button = |colour: u32| div().size(px(12.)).rounded_full().bg(rgb(colour));
    Some(
        h_flex()
            .absolute()
            .top(px(11.))
            .left(px(11.))
            .gap(px(8.))
            .child(button(0xff5f57))
            .child(button(0xfebc2e))
            .child(button(0x28c840)),
    )
}

#[cfg(not(all(feature = "shots", target_os = "macos")))]
fn window_buttons() -> Option<gpui::Div> {
    None
}

impl Render for OrbApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let update_line = self.update_line(cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let body = match (&self.start, &self.workspace) {
            (Some(start), _) => start.clone().into_any_element(),
            (None, Some(workspace)) => workspace.clone().into_any_element(),
            (None, None) => div().into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            // The title bar holds the name and nothing to type into.
            .child(
                TitleBar::new()
                    .child(div().text_sm().text_color(muted).child(APP_NAME))
                    .child(div().flex_1())
                    .children(update_line),
            )
            .children(window_buttons())
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::Root;

    use super::*;

    /// Open the root view in a test window with no key, as on a first run.
    fn first_run(cx: &mut TestAppContext) -> (Entity<OrbApp>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::bind_keys(cx);
        });
        let made: Rc<RefCell<Option<Entity<OrbApp>>>> = Rc::default();
        let keep = made.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let launch = Launch {
                key: None,
                server_url: None,
                #[cfg(feature = "shots")]
                shots: None,
            };
            let app = cx.new(|cx| OrbApp::new(launch, window, cx));
            *keep.borrow_mut() = Some(app.clone());
            Root::new(app, window, cx)
        });
        cx.run_until_parked();
        let app = made.borrow_mut().take().expect("the window built its view");
        (app, cx)
    }

    #[gpui::test]
    fn with_no_key_the_start_view_is_shown(cx: &mut TestAppContext) {
        let (app, cx) = first_run(cx);
        app.read_with(cx, |app, _| {
            assert!(app.start.is_some());
            assert!(app.workspace.is_none());
            assert_eq!(app.key_source, None);
        });
    }

    #[gpui::test]
    fn session_commands_do_nothing_before_there_is_a_key(cx: &mut TestAppContext) {
        let (app, cx) = first_run(cx);
        for keys in &crate::SHORTCUTS[1..] {
            cx.simulate_keystrokes(keys);
        }
        cx.dispatch_action(crate::ChangeKey);
        cx.run_until_parked();
        app.read_with(cx, |app, _| {
            assert!(app.start.is_some());
            assert!(app.workspace.is_none());
        });
    }
}
