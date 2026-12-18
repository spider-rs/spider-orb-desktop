//! The left rail: the sessions, and the account's credits under them.

use gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::link::Link;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, Theme, h_flex, v_flex};
use orb_core::key::{self, Source};
use orb_core::{SessionSnapshot, SessionState, links};

use crate::words;
use crate::workspace::Workspace;

/// The colour of the dot that says where a session is in its life.
fn state_colour(state: &SessionState, theme: &Theme) -> Hsla {
    match state {
        SessionState::Ready => theme.success,
        SessionState::Connecting | SessionState::Loading => theme.warning,
        SessionState::Closed => theme.muted_foreground.opacity(0.5),
        SessionState::Failed(_) => theme.danger,
    }
}

impl Workspace {
    pub(crate) fn rail(
        &self,
        list: &[SessionSnapshot],
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let selected_at = list.iter().position(|s| Some(s.id) == self.selected);
        let rows: Vec<_> = list
            .iter()
            .map(|session| {
                let id = session.id;
                let selected = self.selected == Some(id);
                let line = || div().overflow_hidden().whitespace_nowrap().text_ellipsis();
                h_flex()
                    .id(("session", id.0))
                    .h(px(46.))
                    .pl(px(10.))
                    .pr_1()
                    .gap(px(10.))
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .when(selected, |row| row.bg(theme.list_active))
                    .when(!selected, |row| row.hover(|row| row.bg(theme.list_hover)))
                    .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(8.))
                            .rounded_full()
                            .bg(state_colour(&session.state, theme)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(line().text_sm().child(words::row_title(session)))
                            .child(
                                line()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(words::row_detail(session)),
                            ),
                    )
                    .child(
                        Button::new(("close-session", id.0))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip("Close session")
                            .accessibility_label("Close session")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.remove(id, window, cx);
                            })),
                    )
            })
            .collect();
        let left = words::credits_left(list, selected_at);
        let amount = |label: &'static str, credits: f64| {
            h_flex()
                .justify_between()
                .child(div().text_color(muted).child(label))
                .child(words::credits(credits))
        };
        v_flex()
            .flex_shrink_0()
            .w(px(if narrow { 200. } else { 240. }))
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(36.))
                    .pl_3()
                    .pr_2()
                    .justify_between()
                    .child(div().text_xs().text_color(muted).child("Sessions"))
                    .child(
                        Button::new("rail-new-session")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip("New session")
                            .accessibility_label("New session")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.show_form(window, cx)),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("sessions")
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .gap_0p5()
                    .when(list.is_empty(), |this| {
                        this.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_sm()
                                .text_color(muted)
                                .child("No sessions yet."),
                        )
                    })
                    .children(rows)
                    .overflow_y_scrollbar(),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .p_3()
                    .gap_1p5()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_xs()
                    .child(amount("Credits used", words::credits_used(list)))
                    // The service does not always say what is left, so the line is
                    // there only when it has.
                    .children(left.map(|left| amount("Credits left", left)))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Link::new("add-credits")
                                    .href(links::CREDITS)
                                    .child("Add credits"),
                            )
                            .child(Link::new("rail-docs").href(links::DOCS).child("Docs")),
                    )
                    .when(self.key_source == Source::Environment, |this| {
                        this.child(
                            div()
                                .text_color(muted)
                                .child(format!("Using the key in {}.", key::ENV)),
                        )
                    }),
            )
    }
}
