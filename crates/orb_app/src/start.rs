//! The first view: where a person gives the app their API key.

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::link::Link;
use gpui_component::{ActiveTheme as _, h_flex, v_flex};
use orb_core::{key, links};

use crate::words::APP_NAME;

pub enum StartEvent {
    /// A key was stored. The session view opens with it.
    Ready(String),
    /// The person went back to their sessions without changing the key.
    Cancelled,
}

pub struct StartView {
    key: Entity<InputState>,
    error: Option<SharedString>,
    /// True when sessions are open behind this view, so there is a way back.
    can_cancel: bool,
    /// True when this run's key came from the environment.
    key_in_environment: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StartEvent> for StartView {}

impl StartView {
    pub fn new(
        can_cancel: bool,
        key_in_environment: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Paste your API key")
                .masked(true)
        });
        let on_enter =
            cx.subscribe_in(
                &key,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    InputEvent::Change if this.error.is_some() => {
                        this.error = None;
                        cx.notify();
                    }
                    _ => {}
                },
            );
        Self {
            key,
            error: None,
            can_cancel,
            key_in_environment,
            _subscriptions: vec![on_enter],
        }
    }

    /// Say why the app could not go on with the key it had.
    pub fn with_error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = Some(error.into());
        self
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let pasted = self.key.read(cx).value();
        let Some(cleaned) = key::clean(&pasted) else {
            self.error = Some("Paste your API key first.".into());
            cx.notify();
            return;
        };
        match key::save(&cleaned) {
            Ok(()) => cx.emit(StartEvent::Ready(cleaned)),
            Err(error) => {
                self.error = Some(error.to_string().into());
                cx.notify();
            }
        }
    }
}

impl Render for StartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(400.))
                    .gap_5()
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(APP_NAME),
                            )
                            .child(div().text_color(muted).child(
                                "Open a browser on Spider's cloud, watch the page live and \
                                 drive it from this window.",
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(
                                Button::new("sign-up")
                                    .primary()
                                    .label("Get a free API key")
                                    .on_click(|_, _, cx| cx.open_url(links::SIGN_UP)),
                            )
                            .child(
                                Link::new("have-key")
                                    .href(links::API_KEYS)
                                    .child("I have a key"),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(Input::new(&self.key).aria_label("API key").mask_toggle())
                            .when_some(self.error.clone(), |this, error| {
                                this.child(div().text_sm().text_color(danger).child(error))
                            })
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("continue").label("Continue").on_click(
                                            cx.listener(|this, _, _, cx| this.submit(cx)),
                                        ),
                                    )
                                    .when(self.can_cancel, |this| {
                                        this.child(
                                            Button::new("back")
                                                .ghost()
                                                .label("Back to sessions")
                                                .on_click(cx.listener(|_, _, _, cx| {
                                                    cx.emit(StartEvent::Cancelled)
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(muted)
                            .child("The app keeps the key in this computer's keychain.")
                            .when(self.key_in_environment, |this| {
                                this.child(format!(
                                    "{} is set. The app uses that key first each time it starts.",
                                    key::ENV
                                ))
                            })
                            .child(
                                h_flex()
                                    .gap_4()
                                    .child(
                                        Link::new("pricing").href(links::PRICING).child("Pricing"),
                                    )
                                    .child(Link::new("docs").href(links::DOCS).child("Docs")),
                            ),
                    ),
            )
    }
}
