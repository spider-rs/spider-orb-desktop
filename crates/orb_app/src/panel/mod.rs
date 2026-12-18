//! The right panel and its four tabs.

mod activity;
mod code;
mod local;
mod page;

use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::tab::TabBar;
use gpui_component::{ActiveTheme as _, Sizable as _, v_flex};
use orb_core::SessionSnapshot;

pub use local::LocalPanel;
pub use page::PagePanel;

use crate::workspace::Workspace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTab {
    Activity,
    Page,
    Code,
    LocalApi,
}

impl PanelTab {
    pub const ALL: [PanelTab; 4] = [
        PanelTab::Activity,
        PanelTab::Page,
        PanelTab::Code,
        PanelTab::LocalApi,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PanelTab::Activity => "Activity",
            PanelTab::Page => "Page",
            PanelTab::Code => "Code",
            PanelTab::LocalApi => "Local API",
        }
    }
}

/// The box both kinds of fixed-width text sit in, on the ground the site puts
/// under code.
fn mono_box(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .w_full()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .font_family(theme.mono_font_family.clone())
        .text_xs()
}

/// Code in the fixed-width face. Lines keep their breaks and are never wrapped,
/// since a wrapped line of code reads as two. A long line scrolls sideways.
pub(crate) fn code_block(id: &'static str, text: impl Into<SharedString>, cx: &App) -> Div {
    let text: SharedString = text.into();
    // A last line break would draw as an empty line.
    let text: SharedString = match text.trim_end() {
        trimmed if trimmed.len() == text.len() => text,
        trimmed => trimmed.to_owned().into(),
    };
    mono_box(cx).child(
        div()
            .id(id)
            .p_2()
            .overflow_x_scroll()
            .whitespace_nowrap()
            .child(text),
    )
}

/// One value in the fixed-width face, such as an address or a token. It wraps, so
/// all of it can be read at once.
pub(crate) fn value_block(text: impl Into<SharedString>, cx: &App) -> Div {
    mono_box(cx).p_2().child(text.into())
}

/// A quiet line for a tab that has nothing to show yet.
pub(crate) fn hint(text: &'static str, cx: &App) -> AnyElement {
    div()
        .p_3()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

impl Workspace {
    pub(crate) fn panel(
        &self,
        current: Option<&SessionSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let border = cx.theme().border;
        let selected = PanelTab::ALL
            .iter()
            .position(|tab| *tab == self.tab)
            .unwrap_or(0);
        let body = match self.tab {
            PanelTab::Activity => self.activity_tab(current, cx),
            PanelTab::Page => self.page_tab(current, cx),
            PanelTab::Code => self.code_tab(current, cx),
            PanelTab::LocalApi => self.local_tab(window, cx),
        };
        v_flex()
            .flex_shrink_0()
            .w(px(if crate::workspace::is_narrow(window) {
                300.
            } else {
                400.
            }))
            .border_l_1()
            .border_color(border)
            .child(
                TabBar::new("panel-tabs")
                    .px_2()
                    .underline()
                    .small()
                    .selected_index(selected)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        if let Some(tab) = PanelTab::ALL.get(*index) {
                            this.tab = *tab;
                            if *tab == PanelTab::Activity {
                                this.log_scroll.scroll_to_bottom();
                            }
                            cx.notify();
                        }
                    }))
                    .children(PanelTab::ALL.map(PanelTab::label)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}
