//! The choices a person makes when they open a session.

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::link::Link;
use gpui_component::select::{Select, SelectState};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, IndexPath, Sizable as _, h_flex, v_flex};
use orb_core::{Browser, Captcha, SessionOptions, links};

use crate::address;

type Choice = Entity<SelectState<Vec<SharedString>>>;

/// The names shown for the stealth levels. The first lets the service decide.
const STEALTH: [&str; 4] = ["Automatic", "1", "2", "3"];

fn browser_label(browser: Browser) -> &'static str {
    match browser {
        Browser::Auto => "Automatic",
        Browser::Chrome => "Chrome",
        Browser::Firefox => "Firefox",
        Browser::Servo => "Servo",
        Browser::Lightpanda => "Lightpanda",
    }
}

fn captcha_label(captcha: Captcha) -> &'static str {
    match captcha {
        Captcha::Off => "Do nothing",
        Captcha::Detect => "Detect only",
        Captcha::Solve => "Solve",
    }
}

/// What the form holds, read out of its fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filled {
    pub url: String,
    pub browser: usize,
    pub stealth: usize,
    pub country: String,
    pub captcha: usize,
    pub record: bool,
}

impl Filled {
    /// The options to open a session with. A field that makes no sense falls back to
    /// the default: no first page, the service's choice of browser, no country.
    pub fn options(&self) -> SessionOptions {
        let country: String = self
            .country
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        SessionOptions {
            url: address::tidy(&self.url),
            browser: Browser::ALL.get(self.browser).copied().unwrap_or_default(),
            stealth: self.stealth.min(3) as u8,
            country: (country.len() == 2).then_some(country),
            captcha: Captcha::ALL.get(self.captcha).copied().unwrap_or_default(),
            record: self.record,
            ..SessionOptions::default()
        }
    }
}

pub enum FormEvent {
    /// Enter was pressed in a text field.
    Submit,
}

pub struct NewSessionForm {
    url: Entity<InputState>,
    country: Entity<InputState>,
    browser: Choice,
    stealth: Choice,
    captcha: Choice,
    record: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for NewSessionForm {}

impl NewSessionForm {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("example.com"));
        let country = cx.new(|cx| InputState::new(window, cx).placeholder("Any"));
        let choice = |labels: Vec<SharedString>, at: usize, window: &mut Window, cx: &mut App| {
            cx.new(|cx| SelectState::new(labels, Some(IndexPath::new(at)), window, cx))
        };
        let browsers = Browser::ALL
            .iter()
            .map(|b| browser_label(*b).into())
            .collect();
        let captchas = Captcha::ALL
            .iter()
            .map(|c| captcha_label(*c).into())
            .collect();
        let defaults = SessionOptions::default();
        let captcha_at = Captcha::ALL
            .iter()
            .position(|c| *c == defaults.captcha)
            .unwrap_or(0);
        let submit = |_: &mut Self,
                      _: &Entity<InputState>,
                      event: &InputEvent,
                      _: &mut Window,
                      cx: &mut Context<Self>| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                cx.emit(FormEvent::Submit);
            }
        };
        let _subscriptions = vec![
            cx.subscribe_in(&url, window, submit),
            cx.subscribe_in(&country, window, submit),
        ];
        Self {
            browser: choice(browsers, 0, window, cx),
            stealth: choice(STEALTH.iter().map(|s| (*s).into()).collect(), 0, window, cx),
            captcha: choice(captchas, captcha_at, window, cx),
            url,
            country,
            record: defaults.record,
            _subscriptions,
        }
    }

    /// Put the cursor in the first field. Called when the sheet opens.
    #[cfg(test)]
    pub(crate) fn first_field_is_focused(&self, window: &Window, cx: &App) -> bool {
        use gpui::Focusable as _;
        self.url.focus_handle(cx).is_focused(window)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.url.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn filled(&self, cx: &App) -> Filled {
        let at = |choice: &Choice| {
            choice
                .read(cx)
                .selected_index(cx)
                .map_or(0, |index| index.row)
        };
        Filled {
            url: self.url.read(cx).value().to_string(),
            browser: at(&self.browser),
            stealth: at(&self.stealth),
            country: self.country.read(cx).value().to_string(),
            captcha: at(&self.captcha),
            record: self.record,
        }
    }
}

impl Render for NewSessionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let field = |label: &'static str, hint: &'static str| {
            v_flex()
                .gap_1()
                .child(div().text_sm().child(label))
                .children((!hint.is_empty()).then(|| div().text_xs().text_color(muted).child(hint)))
        };
        v_flex()
            .gap_4()
            .child(
                field("First page", "Leave empty to start on a blank page.")
                    .child(Input::new(&self.url).small().aria_label("First page")),
            )
            .child(
                field("Browser", "").child(
                    Select::new(&self.browser)
                        .small()
                        .accessibility_label("Browser"),
                ),
            )
            .child(
                field(
                    "Stealth",
                    "Automatic raises the level only when a page needs it.",
                )
                .child(
                    Select::new(&self.stealth)
                        .small()
                        .accessibility_label("Stealth level"),
                ),
            )
            .child(
                field("Country", "A two-letter code, such as US or DE.")
                    .child(Input::new(&self.country).small().aria_label("Country code")),
            )
            .child(
                field("When a page shows a CAPTCHA", "").child(
                    Select::new(&self.captcha)
                        .small()
                        .accessibility_label("What to do with a CAPTCHA"),
                ),
            )
            .child(
                Switch::new("record")
                    .small()
                    .checked(self.record)
                    .label("Record the session")
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.record = *on;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child("Sessions use credits.")
                    .child(
                        Link::new("form-pricing")
                            .href(links::PRICING)
                            .child("See pricing"),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_form_gives_the_default_options() {
        let filled = Filled {
            captcha: 2,
            ..Filled::default()
        };
        assert_eq!(filled.options(), SessionOptions::default());
    }

    #[test]
    fn the_fields_become_options() {
        let filled = Filled {
            url: " example.com/shop ".into(),
            browser: 2,
            stealth: 3,
            country: " de ".into(),
            captcha: 0,
            record: true,
        };
        assert_eq!(
            filled.options(),
            SessionOptions {
                url: Some("https://example.com/shop".into()),
                browser: Browser::Firefox,
                stealth: 3,
                country: Some("DE".into()),
                captcha: Captcha::Off,
                record: true,
                ..SessionOptions::default()
            }
        );
    }

    #[test]
    fn a_field_that_makes_no_sense_falls_back() {
        let filled = Filled {
            url: "not an address".into(),
            browser: 99,
            stealth: 99,
            country: "Germany".into(),
            captcha: 99,
            record: false,
        };
        let options = filled.options();
        assert_eq!(options.url, None);
        assert_eq!(options.browser, Browser::Auto);
        assert_eq!(options.stealth, 3);
        assert_eq!(options.country, None);
        assert_eq!(options.captcha, Captcha::Solve);
    }

    #[test]
    fn every_choice_has_a_name() {
        assert_eq!(browser_label(Browser::Auto), "Automatic");
        assert_eq!(STEALTH[0], "Automatic");
        for captcha in Captcha::ALL {
            assert!(!captcha_label(captcha).is_empty());
        }
    }
}
