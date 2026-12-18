//! The "Local API" tab: let other programs on this computer use the open sessions.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::clipboard::Clipboard;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};

use super::{code_block, value_block};
use crate::local_api::{self, Running};
use crate::workspace::Workspace;

/// Off until the person turns it on, and off again each time the app starts.
#[derive(Default)]
pub struct LocalPanel {
    running: Option<Running>,
    error: Option<SharedString>,
}

impl Workspace {
    pub(crate) fn set_local_api(&mut self, on: bool, cx: &mut Context<Self>) {
        self.local.error = None;
        // Dropping what was running stops it, whichever way the switch went.
        self.local.running = None;
        if on {
            match local_api::start(self.sessions.clone(), local_api::PORT) {
                Ok(running) => self.local.running = Some(running),
                Err(error) => self.local.error = Some(error.into()),
            }
        }
        cx.notify();
    }

    pub(super) fn local_tab(&self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let labelled = |label: &'static str,
                        id: &'static str,
                        code: Option<&'static str>,
                        value: String,
                        cx: &Context<Self>| {
            let value: SharedString = value.into();
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .justify_between()
                        .child(div().text_xs().text_color(muted).child(label))
                        .child(
                            Clipboard::new(id)
                                .small()
                                .label("Copy")
                                .value(value.clone()),
                        ),
                )
                .child(match code {
                    Some(id) => code_block(id, value, cx),
                    None => value_block(value, cx),
                })
        };
        v_flex()
            .id("local-tab")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                Switch::new("local-api")
                    .checked(self.local.running.is_some())
                    .label("Local API")
                    .on_change(cx.listener(|this, on: &bool, _, cx| this.set_local_api(*on, cx))),
            )
            .child(div().text_sm().text_color(muted).child(
                "When on, programs on this computer can open and drive sessions with your \
                 key. It listens on 127.0.0.1 only and asks for the token below.",
            ))
            .when_some(self.local.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(danger).child(error))
            })
            .when_some(self.local.running.as_ref(), |this, running| {
                let base = running.base_url();
                this.child(labelled("Address", "copy-address", None, base.clone(), cx))
                    .child(labelled(
                        "Token",
                        "copy-token",
                        None,
                        running.token.clone(),
                        cx,
                    ))
                    .child(div().text_xs().text_color(muted).child(
                        "The examples read the token from SPIDER_ORB_TOKEN. Turning the API \
                         on makes a new token.",
                    ))
                    .child(labelled(
                        "List the sessions",
                        "copy-curl-list",
                        Some("curl-list"),
                        local_api::curl_list(&base),
                        cx,
                    ))
                    .child(labelled(
                        "Open a session",
                        "copy-curl-open",
                        Some("curl-open"),
                        local_api::curl_open(&base),
                        cx,
                    ))
            })
            .child(labelled(
                "Connect an AI agent",
                "copy-agent",
                Some("agent-setup"),
                local_api::agent_setup(),
                cx,
            ))
            .child(div().text_xs().text_color(muted).child(
                "This sets up Claude Code. Any MCP client can run the same program with \
                 mcp after it. While the local API is on, the agent's sessions open in this \
                 window.",
            ))
            .overflow_y_scrollbar()
            .into_any_element()
    }
}
