//! The centre of the window: the live picture, and the clicks, wheel turns and key
//! presses that go from it to the remote page.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, Corners, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, ScrollEvent,
    Styled as _, Window, canvas, div, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::progress::Progress;
use gpui_component::{ActiveTheme as _, h_flex, v_flex};
use orb_core::{Command, SessionSnapshot, SessionState, links};

use crate::input_map::{self, Area, Fit};
use crate::words;
use crate::workspace::{Workspace, WorkspaceEvent};

/// The key context of the picture, for the keys that mean something else there.
pub const PICTURE: &str = "Picture";

/// The shortest pause between two pointer positions sent to the page.
const HOVER_PAUSE: Duration = Duration::from_millis(120);

/// What one notch of a wheel that counts in lines moves, in window pixels.
const WHEEL_LINE: f32 = 40.;

fn area_of(bounds: Bounds<Pixels>) -> Area {
    Area {
        x: f64::from(bounds.origin.x),
        y: f64::from(bounds.origin.y),
        width: f64::from(bounds.size.width),
        height: f64::from(bounds.size.height),
    }
}

fn bounds_of(area: Area) -> Bounds<Pixels> {
    Bounds::new(
        point(px(area.x as f32), px(area.y as f32)),
        size(px(area.width as f32), px(area.height as f32)),
    )
}

impl Workspace {
    /// How the picture on show sits in its area, when the selected session is open
    /// and has a picture.
    fn fit(&self) -> Option<Fit> {
        let picture = self.picture.as_ref()?;
        if Some(picture.session) != self.selected || !self.current()?.state.is_open() {
            return None;
        }
        input_map::fit(self.picture_area.get()?, picture.width, picture.height)
    }

    /// The page position under a window position, with the fit it was read from.
    fn page_point(&self, position: Point<Pixels>) -> Option<(Fit, f64, f64)> {
        let fit = self.fit()?;
        let (x, y) = fit.to_page(f64::from(position.x), f64::from(position.y))?;
        Some((fit, x, y))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The picture takes the keyboard on any click, so typing goes to the page.
        self.picture_focus.focus(window, cx);
        let Some((_, x, y)) = self.page_point(event.position) else {
            return;
        };
        self.hovered_to = Some((x, y));
        self.send(if event.click_count >= 2 {
            Command::DoubleClick { x, y }
        } else {
            Command::Click { x, y }
        });
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent) {
        if self.hovered_at.elapsed() < HOVER_PAUSE {
            return;
        }
        if let Some((_, x, y)) = self.page_point(event.position) {
            self.hovered_at = Instant::now();
            self.hovered_to = Some((x, y));
            self.send(Command::Hover { x, y });
        }
    }

    pub(crate) fn on_scroll_wheel(&mut self, event: &ScrollEvent) {
        let Some((fit, x, y)) = self.page_point(event.position) else {
            return;
        };
        let moved = event.delta.pixel_delta(px(WHEEL_LINE));
        let (dx, dy) = fit.to_scroll(f64::from(moved.x), f64::from(moved.y));
        if dx != 0. || dy != 0. {
            // The page scrolls what is under its pointer, and the last movement may
            // have been too soon after another to be sent.
            if self.hovered_to != Some((x, y)) {
                self.hovered_to = Some((x, y));
                self.send(Command::Hover { x, y });
            }
            self.send(Command::Scroll { dx, dy });
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let shortcut = keystroke.modifiers.platform
            || keystroke.modifiers.control
            || keystroke.modifiers.function;
        if let Some(command) =
            input_map::key_command(&keystroke.key, keystroke.key_char.as_deref(), shortcut)
            && self.fit().is_some()
        {
            self.send(command);
            cx.stop_propagation();
        }
    }

    pub(crate) fn viewer(
        &self,
        current: Option<&SessionSnapshot>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (ground, ring) = (theme.muted, theme.ring);
        let loading = current.is_some_and(|s| s.state == SessionState::Loading || s.busy);
        let shown = self
            .picture
            .as_ref()
            .filter(|picture| Some(picture.session) == self.selected)
            .map(|picture| (picture.image.clone(), picture.width, picture.height));
        let has_picture = shown.is_some();
        let area = self.picture_area.clone();
        let focused = self.picture_focus.clone();

        div()
            .id("picture")
            .relative()
            .flex_1()
            .min_w_0()
            .bg(ground)
            .key_context(PICTURE)
            .track_focus(&self.picture_focus)
            .on_action(cx.listener(|this, _: &crate::PageTab, _, _| {
                this.send(Command::Key("Tab".to_owned()));
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(
                cx.listener(|this, event: &MouseMoveEvent, _, _| this.on_mouse_move(event)),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, _| this.on_scroll_wheel(event)))
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_key_down(event, cx)),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let now = Some(area_of(bounds));
                        if area.get() != now {
                            area.set(now);
                            // The view reads the area to size the remote page.
                            window.request_animation_frame();
                        }
                    },
                    move |bounds, _, window, cx| {
                        let Some((image, width, height)) = shown else {
                            return;
                        };
                        let Some(fit) = input_map::fit(area_of(bounds), width, height) else {
                            return;
                        };
                        let drawn = bounds_of(fit.drawn);
                        let _ =
                            window.paint_image(drawn, drawn, Corners::default(), image, 0, false);
                        // A thin frame says the keyboard goes to the page.
                        if focused.is_focused(window) {
                            window.paint_quad(gpui::outline(
                                drawn,
                                ring.opacity(0.6),
                                gpui::BorderStyle::Solid,
                            ));
                        }
                        let _ = cx;
                    },
                )
                .absolute()
                .size_full(),
            )
            .when(loading, |this| {
                this.child(
                    div().absolute().top_0().left_0().w_full().child(
                        Progress::new("page-loading")
                            .loading(true)
                            .h(px(2.))
                            .accessibility_label("The page is loading or busy"),
                    ),
                )
            })
            .children(self.state_note(current, has_picture, cx))
    }

    /// The words over the picture when there is something to say: no session, one
    /// that is still connecting, one that ended, one that failed.
    fn state_note(
        &self,
        current: Option<&SessionSnapshot>,
        has_picture: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        let (muted, background, border) = (theme.muted_foreground, theme.background, theme.border);
        let radius = theme.radius;
        let new_session = |cx: &Context<Self>| {
            Button::new("note-new-session")
                .label("New session")
                .on_click(cx.listener(|this, _, window, cx| this.show_form(window, cx)))
        };
        let (title, detail, buttons): (String, Option<String>, Vec<Button>) = match current {
            None => (
                "No session is open".into(),
                Some("Open one to see a page here.".into()),
                vec![new_session(cx).primary()],
            ),
            Some(session) => match &session.state {
                SessionState::Connecting => ("Connecting to the browser".into(), None, vec![]),
                SessionState::Ready | SessionState::Loading if has_picture => return None,
                SessionState::Ready | SessionState::Loading => (
                    "Waiting for the first picture".into(),
                    Some(words::state_word(&session.state).into()),
                    vec![],
                ),
                SessionState::Closed => {
                    ("This session has ended".into(), None, vec![new_session(cx)])
                }
                SessionState::Failed(reason) => {
                    let mut buttons = vec![
                        Button::new("try-again")
                            .primary()
                            .label("Try again")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.try_again(window, cx)),
                            ),
                    ];
                    if words::is_auth_failure(&session.state) {
                        buttons.push(Button::new("change-key").label("Change key").on_click(
                            cx.listener(|_, _, _, cx| {
                                cx.emit(WorkspaceEvent::ChangeKey);
                            }),
                        ));
                    }
                    if words::is_out_of_credits(&session.state) {
                        buttons.push(
                            Button::new("add-credits-note")
                                .label("Add credits")
                                .on_click(|_, _, cx| cx.open_url(links::CREDITS)),
                        );
                    }
                    ("This session failed".into(), Some(reason.clone()), buttons)
                }
            },
        };
        Some(
            v_flex()
                .absolute()
                .size_full()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    v_flex()
                        .max_w(px(420.))
                        .p_4()
                        .gap_2()
                        .items_center()
                        .rounded(radius)
                        .border_1()
                        .border_color(border)
                        .bg(background)
                        .child(div().child(title))
                        .children(detail.map(|detail| {
                            div()
                                .text_sm()
                                .text_color(muted)
                                .text_center()
                                .child(detail)
                        }))
                        .when(!buttons.is_empty(), |this| {
                            this.child(h_flex().pt_1().gap_2().children(buttons))
                        }),
                )
                .into_any_element(),
        )
    }
}
