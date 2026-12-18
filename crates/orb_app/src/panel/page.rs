//! The "Page" tab: read the page's HTML, take a screenshot, or extract its data.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, ClipboardItem, Context, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, SharedString, Styled as _, StyledImage as _, div, img,
    prelude::FluentBuilder as _,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::clipboard::Clipboard;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use orb_core::{OrbError, Reply, Request, SessionSnapshot};

use super::{code_block, hint};
use crate::words;
use crate::workspace::Workspace;

/// The most text shown in the panel. Copy always gives all of it.
const SHOWN: usize = 20_000;

/// What a request gave back.
pub enum PageResult {
    Text {
        what: &'static str,
        /// All of it, for Copy.
        full: SharedString,
        /// The start of it, for the panel.
        shown: SharedString,
    },
    Screenshot(Arc<Image>),
    Failed(SharedString),
}

impl PageResult {
    fn of(reply: Result<Reply, OrbError>) -> Self {
        let text = |what, full: String| PageResult::Text {
            what,
            shown: words::preview(&full, SHOWN).into(),
            full: full.into(),
        };
        match reply {
            Ok(Reply::Html(html)) => text("HTML", html),
            Ok(Reply::Scrape(data) | Reply::Look(data)) => text(
                "Data",
                serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string()),
            ),
            Ok(Reply::Screenshot(png)) => {
                PageResult::Screenshot(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
            }
            Ok(Reply::View(jpeg)) => {
                PageResult::Screenshot(Arc::new(Image::from_bytes(ImageFormat::Jpeg, jpeg)))
            }
            Err(error) => PageResult::Failed(error.to_string().into()),
        }
    }
}

#[derive(Default)]
pub struct PagePanel {
    /// The name of the request that is running.
    busy: Option<&'static str>,
    result: Option<PageResult>,
    /// What came of "Save as".
    saved: Option<SharedString>,
    /// Counts requests, so a late answer to an old one is dropped.
    run: u64,
}

impl PagePanel {
    /// True once a request has been answered.
    #[cfg(feature = "shots")]
    pub(crate) fn has_result(&self) -> bool {
        self.result.is_some()
    }
}

/// Where "Save as" starts: the Downloads folder if there is one, else the home folder.
fn save_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

impl Workspace {
    /// Forget the last result. Called when another session is selected.
    pub(crate) fn clear_page_result(&mut self, cx: &mut Context<Self>) {
        if let Some(PageResult::Screenshot(image)) = self.page.result.take() {
            image.remove_asset(cx);
        }
        self.page.busy = None;
        self.page.saved = None;
        self.page.run += 1;
    }

    pub(crate) fn run_request(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        self.clear_page_result(cx);
        self.page.busy = Some(match request {
            Request::Html => "Getting the HTML",
            Request::Screenshot | Request::View => "Taking a screenshot",
            Request::Scrape | Request::Look => "Extracting data",
        });
        let run = self.page.run;
        let reply = self.sessions.request(id, request);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                if this.page.run != run {
                    return;
                }
                this.page.busy = None;
                this.page.result = Some(PageResult::of(reply));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_screenshot(&mut self, cx: &mut Context<Self>) {
        let Some(PageResult::Screenshot(image)) = &self.page.result else {
            return;
        };
        let image = image.clone();
        let chosen = cx.prompt_for_new_path(&save_folder(), Some("screenshot.png"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(&path, &image.bytes).map(|()| path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.page.saved = Some(match written {
                    Ok(path) => format!("Saved to {}", path.display()).into(),
                    Err(error) => format!("Could not save the file: {error}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn page_tab(
        &self,
        current: Option<&SessionSnapshot>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(session) = current else {
            return hint("Open a session to read its page.", cx);
        };
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let idle = session.state.is_open() && self.page.busy.is_none();
        let ask = |id: &'static str, label: &'static str, request: Request| {
            Button::new(id)
                .small()
                .label(label)
                .disabled(!idle)
                .on_click(cx.listener(move |this, _, _, cx| this.run_request(request.clone(), cx)))
        };
        let result = match &self.page.result {
            None => None,
            Some(PageResult::Failed(error)) => Some(
                div()
                    .text_sm()
                    .text_color(danger)
                    .child(error.clone())
                    .into_any_element(),
            ),
            Some(PageResult::Text { what, full, shown }) => Some(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_sm().child(*what))
                            .child(
                                Clipboard::new("copy-result")
                                    .small()
                                    .label("Copy")
                                    .value(full.clone()),
                            ),
                    )
                    .child(code_block("result-text", shown.clone(), cx))
                    .into_any_element(),
            ),
            Some(PageResult::Screenshot(image)) => Some(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_sm().child("Screenshot"))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("copy-screenshot")
                                            .ghost()
                                            .small()
                                            .label("Copy")
                                            .on_click({
                                                let image = image.clone();
                                                move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_image(&image),
                                                    );
                                                }
                                            }),
                                    )
                                    .child(
                                        Button::new("save-screenshot")
                                            .ghost()
                                            .small()
                                            .label("Save as")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_screenshot(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        img(image.clone())
                            .w_full()
                            .object_fit(ObjectFit::Contain)
                            .border_1()
                            .border_color(theme.border),
                    )
                    .when_some(self.page.saved.clone(), |this, saved| {
                        this.child(div().text_xs().text_color(muted).child(saved))
                    })
                    .into_any_element(),
            ),
        };
        v_flex()
            .id("page-tab")
            .size_full()
            .p_3()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(ask("get-html", "Get HTML", Request::Html))
                    .child(ask("screenshot", "Screenshot", Request::Screenshot))
                    .child(ask("extract", "Extract data", Request::Scrape)),
            )
            .when_some(self.page.busy, |this, busy| {
                this.child(div().text_sm().text_color(muted).child(busy))
            })
            .when(self.page.busy.is_none() && result.is_none(), |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(if session.state.is_open() {
                            "Results show here."
                        } else {
                            "The session is not open."
                        }),
                )
            })
            .children(result)
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_and_data_become_text_with_all_of_it_kept_for_copy() {
        let long = "x".repeat(SHOWN + 500);
        let PageResult::Text { what, full, shown } = PageResult::of(Ok(Reply::Html(long.clone())))
        else {
            panic!("HTML is text");
        };
        assert_eq!(what, "HTML");
        assert_eq!(full.as_ref(), long);
        assert!(shown.len() < full.len());
        assert!(shown.contains("500 more characters"));

        let data = serde_json::json!({"title": "Example"});
        let PageResult::Text { what, full, .. } = PageResult::of(Ok(Reply::Scrape(data))) else {
            panic!("data is text");
        };
        assert_eq!(what, "Data");
        assert_eq!(full.as_ref(), "{\n  \"title\": \"Example\"\n}");
    }

    #[test]
    fn an_error_is_shown_in_the_core_s_own_words() {
        let PageResult::Failed(text) = PageResult::of(Err(OrbError::Timeout)) else {
            panic!("an error is a failure");
        };
        assert_eq!(text.as_ref(), OrbError::Timeout.to_string());
    }

    #[test]
    fn a_screenshot_keeps_its_bytes() {
        let PageResult::Screenshot(image) = PageResult::of(Ok(Reply::Screenshot(vec![1, 2, 3])))
        else {
            panic!("a screenshot is a picture");
        };
        assert_eq!(image.bytes, vec![1, 2, 3]);
    }
}
