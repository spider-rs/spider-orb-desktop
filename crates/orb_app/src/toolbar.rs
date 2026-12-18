//! The bar under the title bar: back, forward, reload, the address and "New session".

use gpui::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex};
use orb_core::{Command, SessionSnapshot, SessionState};

use crate::workspace::Workspace;

impl Workspace {
    /// Hide the side panel, or bring it back. The page is resized to the room it gets.
    pub(crate) fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.panel_hidden = !self.panel_hidden;
        if !self.panel_hidden && self.tab == crate::panel::PanelTab::Activity {
            self.log_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    pub(crate) fn toolbar(
        &self,
        current: Option<&SessionSnapshot>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (bar, border) = (theme.muted, theme.border);
        let open = current.is_some_and(|s| s.state.is_open());
        let loading = current.is_some_and(|s| s.state == SessionState::Loading);
        let page_button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .disabled(!open)
        };
        h_flex()
            .flex_shrink_0()
            .h(px(44.))
            .px_3()
            .gap_1()
            .bg(bar)
            .border_b_1()
            .border_color(border)
            .child(
                page_button("back", IconName::ArrowLeft, "Back")
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Back))),
            )
            .child(
                page_button("forward", IconName::ArrowRight, "Forward")
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Forward))),
            )
            .child(if loading {
                page_button("stop", IconName::Close, "Stop loading")
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Stop)))
            } else {
                page_button("reload", IconName::RotateCw, "Reload")
                    .on_click(cx.listener(|this, _, _, _| this.reload()))
            })
            .child(
                div().flex_1().min_w_0().mx_2().child(
                    Input::new(&self.address)
                        .small()
                        .aria_label("Address")
                        .prefix(IconName::Globe),
                ),
            )
            .child({
                let (icon, label) = if self.panel_hidden {
                    (IconName::PanelRightOpen, "Show the side panel")
                } else {
                    (IconName::PanelRightClose, "Hide the side panel")
                };
                Button::new("toggle-panel")
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(label)
                    .accessibility_label(label)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(cx)))
            })
            .child(
                Button::new("new-session")
                    .primary()
                    .small()
                    .icon(IconName::Plus)
                    .label("New session")
                    .on_click(cx.listener(|this, _, window, cx| this.show_form(window, cx))),
            )
    }

    /// One line above the view for something that did not work, with a way to put
    /// it away.
    pub(crate) fn notice_bar(
        &self,
        notice: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        h_flex()
            .flex_shrink_0()
            .px_3()
            .py_1p5()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .text_color(theme.danger)
            .child(div().flex_1().min_w_0().child(notice))
            .child(
                Button::new("dismiss-notice")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .accessibility_label("Dismiss")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        cx.notify();
                    })),
            )
    }
}
