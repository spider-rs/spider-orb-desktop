//! The "Activity" tab: the session's log, oldest first, kept at its newest line.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme as _, h_flex, v_flex};
use orb_core::{LogKind, SessionSnapshot};

use super::hint;
use crate::words;
use crate::workspace::Workspace;

impl Workspace {
    pub(super) fn activity_tab(
        &self,
        current: Option<&SessionSnapshot>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(session) = current else {
            return hint("Open a session to see what it does.", cx);
        };
        let log = self.sessions.log(session.id);
        if log.is_empty() {
            return hint("Nothing has happened yet.", cx);
        }
        // The scroll still holds where the list stood when it was last drawn. If that was
        // its end, it goes on to the new end. Someone reading further up is left there.
        let below = self.log_scroll.max_offset().y + self.log_scroll.offset().y;
        if below < px(4.) {
            self.log_scroll.scroll_to_bottom();
        }
        let theme = cx.theme();
        let (muted, danger, text) = (theme.muted_foreground, theme.danger, theme.foreground);
        let mono = theme.mono_font_family.clone();
        let lines = log.into_iter().map(|entry| {
            let failed = entry.kind == LogKind::Error;
            h_flex()
                .items_start()
                .gap_2()
                .px_3()
                .py_0p5()
                .text_xs()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(34.))
                        .font_family(mono.clone())
                        .text_color(muted)
                        .child(words::log_time(session.opened_at, entry.at)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(58.))
                        .text_color(if failed { danger } else { muted })
                        .child(words::log_kind(entry.kind)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if failed { danger } else { text })
                        .child(entry.text),
                )
        });
        div()
            .relative()
            .size_full()
            .child(
                v_flex()
                    .id("activity-log")
                    .size_full()
                    .py_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.log_scroll)
                    .children(lines),
            )
            .vertical_scrollbar(&self.log_scroll)
            .into_any_element()
    }
}
