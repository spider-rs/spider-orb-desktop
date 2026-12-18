//! The session view: the bar of page controls, the list of sessions, the live
//! picture and the side panel.
//!
//! This file holds the state and what changes it. Each part of the view draws itself
//! in a file of its own: `toolbar`, `rail`, `viewer` and `panel`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, Styled as _, Subscription, Task,
    Window, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{WindowExt as _, h_flex, v_flex};
use orb_core::key::Source;
use orb_core::{
    Command, SessionId, SessionOptions, SessionSnapshot, SessionState, Sessions, Update,
};

use crate::address;
use crate::input_map::{self, Area};
use crate::new_session::{FormEvent, NewSessionForm};
use crate::panel::{LocalPanel, PagePanel, PanelTab};
use crate::picture::{self, Picture};
use crate::snippet::Language;

pub enum WorkspaceEvent {
    /// The person asked to give another key.
    ChangeKey,
}

pub struct Workspace {
    pub(crate) sessions: Sessions,
    pub(crate) key_source: Source,
    pub(crate) selected: Option<SessionId>,

    // The bar.
    pub(crate) address: Entity<InputState>,
    /// The address last written into the field, so it is written once per change.
    address_shown: String,
    form: Entity<NewSessionForm>,
    pub(crate) notice: Option<SharedString>,

    // The picture.
    pub(crate) picture_focus: FocusHandle,
    pub(crate) picture: Option<Picture>,
    decoding: bool,
    /// Where the picture's area was laid out last, in window pixels.
    pub(crate) picture_area: Rc<Cell<Option<Area>>>,
    pub(crate) hovered_at: Instant,
    /// Where on the page the pointer was last sent.
    pub(crate) hovered_to: Option<(f64, f64)>,
    window_active: bool,
    /// The page size each session was last asked for.
    sized: HashMap<SessionId, (u32, u32)>,
    /// The size about to be asked for, once the area has stopped changing.
    size_wanted: Option<(SessionId, (u32, u32))>,
    _resize: Task<()>,

    // The side panel.
    pub(crate) tab: PanelTab,
    /// The side panel is hidden and the page has its room.
    pub(crate) panel_hidden: bool,
    pub(crate) log_scroll: ScrollHandle,
    pub(crate) page: PagePanel,
    pub(crate) language: Language,
    pub(crate) local: LocalPanel,

    _updates: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

/// The session to select when `removed` goes: the one after it, else the one before.
pub fn neighbour(ids: &[SessionId], removed: SessionId) -> Option<SessionId> {
    let at = ids.iter().position(|id| *id == removed)?;
    ids.get(at + 1)
        .or_else(|| at.checked_sub(1).and_then(|before| ids.get(before)))
        .copied()
}

/// Whether the window is in front. A run that takes pictures shows no window, and
/// its sessions must stay live all the same.
fn is_active(window: &Window) -> bool {
    cfg!(feature = "shots") || window.is_window_active()
}

/// The address to show for a session: where it is, or until it has loaded a page,
/// where it was opened.
fn shown_address(session: &SessionSnapshot) -> String {
    if session.url.trim().is_empty() {
        session.options.url.clone().unwrap_or_default()
    } else {
        session.url.clone()
    }
}

/// Below this width the rail and the side panel give some of their room to the page.
const NARROW: f32 = 1100.;

/// True when the window is too narrow for the side columns at their full width.
pub(crate) fn is_narrow(window: &Window) -> bool {
    window.viewport_size().width < px(NARROW)
}

/// How long the picture's area must hold still before the page is resized to it.
const RESIZE_PAUSE: Duration = Duration::from_millis(250);

/// True while a session can still be told to start or stop its pictures.
fn takes_commands(state: &SessionState) -> bool {
    !matches!(state, SessionState::Closed | SessionState::Failed(_))
}

impl Workspace {
    pub fn new(
        sessions: Sessions,
        key_source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Type a web address"));
        let form = cx.new(|cx| NewSessionForm::new(window, cx));

        // The one task that waits for changes. It reads nothing from an update but
        // which session it is about; what changed is read from `Sessions` on render.
        let mut updates = sessions.subscribe();
        let _updates = cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = updates.next().await {
                let mut batch = vec![first];
                while let Some(more) = updates.try_next() {
                    batch.push(more);
                }
                let told = this.update_in(cx, |this, window, cx| {
                    this.on_updates(&batch, window, cx);
                });
                if told.is_err() {
                    break;
                }
            }
        });

        let _subscriptions = vec![
            cx.subscribe_in(
                &address,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.navigate(window, cx);
                    }
                },
            ),
            cx.subscribe_in(&form, window, |this, _, _: &FormEvent, window, cx| {
                this.open_from_form(window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.set_window_active(is_active(window), cx);
            }),
            cx.on_app_quit(|this, _| {
                this.sessions.close_all();
                this.local = LocalPanel::default();
                async {}
            }),
        ];

        Self {
            sessions,
            key_source,
            selected: None,
            address,
            address_shown: String::new(),
            form,
            notice: None,
            picture_focus: cx.focus_handle(),
            picture: None,
            decoding: false,
            picture_area: Rc::new(Cell::new(None)),
            hovered_at: Instant::now(),
            hovered_to: None,
            window_active: is_active(window),
            sized: HashMap::new(),
            size_wanted: None,
            _resize: Task::ready(()),
            tab: PanelTab::Activity,
            panel_hidden: false,
            log_scroll: ScrollHandle::new(),
            page: PagePanel::default(),
            language: Language::TypeScript,
            local: LocalPanel::default(),
            _updates,
            _subscriptions,
        }
    }

    /// Close every session. Called before the view is replaced by one on another key.
    pub fn close_all(&self) {
        self.sessions.close_all();
    }

    /// The selected session as it stands now.
    pub(crate) fn current(&self) -> Option<SessionSnapshot> {
        self.sessions.get(self.selected?)
    }

    // What the core reports.

    fn on_updates(&mut self, batch: &[Update], window: &mut Window, cx: &mut Context<Self>) {
        let mut new_frame = false;
        for update in batch {
            match *update {
                Update::Frame(id) if self.selected == Some(id) => new_frame = true,
                Update::Changed(id) if self.selected == Some(id) => {
                    self.show_address(window, cx);
                }
                // A program opened it through the local API. With nothing else on
                // show, the person sees it at once, unless they are typing an address.
                Update::Opened(id)
                    if self.selected.is_none()
                        && self.sessions.get(id).is_some()
                        && !self.address.focus_handle(cx).is_focused(window) =>
                {
                    self.select(id, window, cx);
                }
                Update::Removed(id) if self.selected == Some(id) => {
                    self.selected = None;
                    self.drop_picture(window, cx);
                    if let Some(last) = self.sessions.list().last().map(|s| s.id) {
                        self.select(last, window, cx);
                    }
                }
                _ => {}
            }
        }
        if new_frame {
            self.decode_next(window, cx);
        }
        cx.notify();
    }

    /// Decode the selected session's newest frame, unless that frame is the one on
    /// show or a decode is already running. A frame is decoded once, here, and then
    /// painted from memory for as long as it is on show.
    fn decode_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.decoding {
            return;
        }
        let Some(id) = self.selected else { return };
        let Some(frame) = self.sessions.frame(id) else {
            return;
        };
        if self
            .picture
            .as_ref()
            .is_some_and(|shown| shown.session == id && shown.seq == frame.seq)
        {
            return;
        }
        self.decoding = true;
        let renderer = cx.svg_renderer();
        let decoded = cx
            .background_executor()
            .spawn(async move { picture::decode(id, &frame, renderer) });
        cx.spawn_in(window, async move |this, cx| {
            let decoded = decoded.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.decoding = false;
                if let Some(decoded) = decoded
                    && this.selected == Some(decoded.session)
                {
                    this.drop_picture(window, cx);
                    this.picture = Some(decoded);
                    cx.notify();
                }
                // A newer frame may have come in while this one was decoded.
                this.decode_next(window, cx);
            });
        })
        .detach();
    }

    /// Let go of the picture on show and of the memory the window drew it from.
    fn drop_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.picture.take() {
            cx.drop_image(old.image, Some(window));
        }
    }

    /// Write the selected session's address into the field, unless the person is
    /// typing there.
    fn show_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self
            .current()
            .map(|s| shown_address(&s))
            .unwrap_or_default();
        if url == self.address_shown || self.address.focus_handle(cx).is_focused(window) {
            return;
        }
        self.address_shown.clone_from(&url);
        self.address
            .update(cx, |input, cx| input.set_value(url, window, cx));
    }

    /// Ask the selected session for a page the shape of the picture's area, so the
    /// picture fills it. Waits until the area has stopped changing, since a window
    /// being dragged to a new size passes through many.
    fn match_page_size(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        if !self.sessions.get(id).is_some_and(|s| s.state.is_open()) {
            return;
        }
        // A program clicks at positions it has read, and a new size would move them.
        if self.sessions.is_by_program(id) {
            return;
        }
        let Some(size) = self.picture_area.get().and_then(input_map::page_size) else {
            return;
        };
        let wanted = (id, size);
        if self.sized.get(&id) == Some(&size) || self.size_wanted == Some(wanted) {
            return;
        }
        self.size_wanted = Some(wanted);
        // Replacing the task drops the wait for a size that is no longer wanted.
        self._resize = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_PAUSE).await;
            let _ = this.update(cx, |this, _| {
                if this.size_wanted.take() != Some(wanted) {
                    return;
                }
                if this.sessions.get(id).is_some_and(|s| s.state.is_open()) {
                    let (width, height) = size;
                    this.sessions.send(id, Command::Resize { width, height });
                    this.sized.insert(id, size);
                }
            });
        });
    }

    // Which session is live. Only the selected one is, and only while the window is
    // in front.

    fn set_live(&self, id: SessionId, live: bool) {
        if self
            .sessions
            .get(id)
            .is_some_and(|s| takes_commands(&s.state))
        {
            self.sessions.send(id, Command::SetLive(live));
        }
    }

    fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active == self.window_active {
            return;
        }
        self.window_active = active;
        if active {
            if let Some(id) = self.selected {
                self.set_live(id, true);
            }
        } else {
            for session in self.sessions.list() {
                self.set_live(session.id, false);
            }
        }
        cx.notify();
    }

    pub(crate) fn select(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == Some(id) {
            return;
        }
        if let Some(old) = self.selected.replace(id) {
            self.set_live(old, false);
        }
        if self.window_active {
            self.set_live(id, true);
        }
        self.drop_picture(window, cx);
        self.hovered_to = None;
        self.clear_page_result(cx);
        self.address_shown.clear();
        let url = self
            .current()
            .map(|s| shown_address(&s))
            .unwrap_or_default();
        self.address_shown.clone_from(&url);
        self.address
            .update(cx, |input, cx| input.set_value(url, window, cx));
        self.log_scroll.scroll_to_bottom();
        self.decode_next(window, cx);
        cx.notify();
    }

    // Opening and closing.

    pub(crate) fn open(
        &mut self,
        options: SessionOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.sessions.open(options) {
            Ok(id) => {
                self.notice = None;
                self.select(id, window, cx);
            }
            Err(error) => self.notice = Some(error.to_string().into()),
        }
        cx.notify();
    }

    /// Show the sheet of choices for a new session.
    pub fn show_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (form, form_to_focus) = (self.form.clone(), self.form.clone());
        let this = cx.weak_entity();
        window.open_sheet(cx, move |sheet, _, _| {
            let this = this.clone();
            sheet
                .title("New session")
                .size(px(360.))
                .child(form.clone())
                .footer(
                    Button::new("open-session")
                        .primary()
                        .label("Open session")
                        .on_click(move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| this.open_from_form(window, cx));
                        }),
                )
        });
        form_to_focus.update(cx, |form, cx| form.focus(window, cx));
    }

    fn open_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = self.form.read(cx).filled(cx).options();
        window.close_sheet(cx);
        self.open(options, window, cx);
    }

    /// Forget a session, closing it first if it is open.
    pub(crate) fn remove(&mut self, id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<SessionId> = self.sessions.list().iter().map(|s| s.id).collect();
        let next = neighbour(&ids, id);
        self.sessions.remove(id);
        self.sized.retain(|sized, _| *sized != id);
        if self.selected == Some(id) {
            self.selected = None;
            self.drop_picture(window, cx);
            self.clear_page_result(cx);
            match next {
                Some(next) => self.select(next, window, cx),
                None => self.show_address(window, cx),
            }
        }
        cx.notify();
    }

    /// Close the selected session. One that has already ended is taken off the list.
    pub fn close_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.current() else {
            return;
        };
        if takes_commands(&session.state) {
            self.sessions.send(session.id, Command::Close);
        } else {
            self.remove(session.id, window, cx);
        }
    }

    /// Open a session like the one that failed, on the page it was on.
    pub(crate) fn try_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.current() else {
            return;
        };
        let mut options = session.options;
        if !session.url.trim().is_empty() {
            options.url = Some(session.url);
        }
        self.sessions.remove(session.id);
        self.selected = None;
        self.drop_picture(window, cx);
        self.open(options, window, cx);
    }

    // The bar's commands.

    /// Send a command to the selected session if it can take one.
    pub(crate) fn send(&self, command: Command) {
        if let Some(session) = self.current()
            && session.state.is_open()
        {
            self.sessions.send(session.id, command);
        }
    }

    pub fn reload(&mut self) {
        self.send(Command::Reload);
    }

    pub fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.address.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Load what is typed in the address field. With no open session, one is opened
    /// on that address.
    fn navigate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.address.read(cx).value();
        let Some(url) = address::tidy(&typed) else {
            self.notice = Some("That is not a web address. Try one like example.com.".into());
            cx.notify();
            return;
        };
        self.notice = None;
        match self.current() {
            Some(session) if takes_commands(&session.state) => {
                self.sessions.send(session.id, Command::Navigate(url));
            }
            _ => {
                let options = SessionOptions {
                    url: Some(url),
                    ..SessionOptions::default()
                };
                self.open(options, window, cx);
            }
        }
        self.picture_focus.focus(window, cx);
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.match_page_size(cx);
        let list = self.sessions.list();
        let current = self
            .selected
            .and_then(|id| list.iter().find(|s| s.id == id).cloned());
        v_flex()
            .size_full()
            .child(self.toolbar(current.as_ref(), cx))
            .when_some(self.notice.clone(), |this, notice| {
                this.child(self.notice_bar(notice, cx))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.rail(&list, is_narrow(window), cx))
                    .child(self.viewer(current.as_ref(), cx))
                    .when(!self.panel_hidden, |this| {
                        this.child(self.panel(current.as_ref(), window, cx))
                    }),
            )
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod window_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_session_selects_the_next_then_the_one_before() {
        let ids = [SessionId(1), SessionId(2), SessionId(3)];
        assert_eq!(neighbour(&ids, SessionId(1)), Some(SessionId(2)));
        assert_eq!(neighbour(&ids, SessionId(2)), Some(SessionId(3)));
        assert_eq!(neighbour(&ids, SessionId(3)), Some(SessionId(2)));
        assert_eq!(neighbour(&[SessionId(7)], SessionId(7)), None);
        assert_eq!(neighbour(&ids, SessionId(9)), None);
    }

    #[test]
    fn an_ended_session_is_not_sent_commands() {
        assert!(takes_commands(&SessionState::Connecting));
        assert!(takes_commands(&SessionState::Loading));
        assert!(takes_commands(&SessionState::Ready));
        assert!(!takes_commands(&SessionState::Closed));
        assert!(!takes_commands(&SessionState::Failed("x".into())));
    }
}
