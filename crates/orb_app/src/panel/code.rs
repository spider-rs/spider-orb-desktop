//! The "Code" tab: the selected session as a snippet for the public SDK.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div,
};
use gpui_component::clipboard::Clipboard;
use gpui_component::link::Link;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tab::TabBar;
use gpui_component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use orb_core::{SessionOptions, SessionSnapshot, links};

use super::code_block;
use crate::snippet::{self, Language};
use crate::workspace::Workspace;

impl Workspace {
    pub(super) fn code_tab(
        &self,
        current: Option<&SessionSnapshot>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        // With no session there is still something useful to copy: the plain start.
        let defaults = SessionOptions::default();
        let (options, address) = current.map_or((&defaults, ""), |s| (&s.options, s.url.as_str()));
        let code: SharedString = snippet::snippet(self.language, options, address).into();
        let selected = Language::SHOWN
            .iter()
            .position(|language| *language == self.language)
            .unwrap_or(0);
        v_flex()
            .id("code-tab")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                TabBar::new("code-language")
                    .segmented()
                    .small()
                    .selected_index(selected)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        if let Some(language) = Language::SHOWN.get(*index) {
                            this.language = *language;
                            cx.notify();
                        }
                    }))
                    .children(Language::SHOWN.map(Language::label)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child("Add the SDK"))
                    .child(code_block("install-code", self.language.install(), cx)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_xs().text_color(muted).child(
                                if current.is_some() {
                                    "This session"
                                } else {
                                    "A new session"
                                },
                            ))
                            .child(
                                Clipboard::new("copy-code")
                                    .small()
                                    .label("Copy")
                                    .value(code.clone()),
                            ),
                    )
                    .child(code_block("session-code", code, cx)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child("The code reads your key from SPIDER_API_KEY. The app never writes the key here.")
                    .child(Link::new("sdk").href(links::SDK).child("SDK on GitHub")),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }
}
