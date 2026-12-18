//! Light and dark colours, following the system.
//!
//! The values are the colour tokens of orb.spider.cloud, written as that site's CSS
//! writes them: hue in degrees, then saturation and lightness in percent. The views
//! read gpui-component's theme and never a colour of their own, so this file is the
//! only place a colour is chosen.

use gpui::{App, Hsla, Window, hsla};
use gpui_component::{ActiveTheme as _, Theme, ThemeMode};

/// One colour as the site's CSS gives it.
#[derive(Clone, Copy)]
struct Hsl(f32, f32, f32);

impl Hsl {
    fn colour(self) -> Hsla {
        hsla(self.0 / 360., self.1 / 100., self.2 / 100., 1.)
    }
}

/// The site's tokens for one scheme.
struct Tokens {
    background: Hsl,
    foreground: Hsl,
    muted_foreground: Hsl,
    rule: Hsl,
    /// The ground under code, and here under bars and panels too.
    code_background: Hsl,
    /// The green for text, links and the main button.
    accent_ink: Hsl,
    /// The green a pressed or hovered main button moves to.
    accent_deep: Hsl,
    /// Text on the main button.
    on_accent: Hsl,
    danger: Hsl,
    warning: Hsl,
}

const DARK: Tokens = Tokens {
    background: Hsl(223., 24., 6.),
    foreground: Hsl(210., 40., 98.),
    muted_foreground: Hsl(215., 20.2, 65.1),
    rule: Hsl(216., 15., 30.),
    code_background: Hsl(222., 30., 10.),
    accent_ink: Hsl(142., 71., 55.),
    accent_deep: Hsl(142., 71., 45.),
    on_accent: Hsl(223., 24., 6.),
    danger: Hsl(0., 84., 70.),
    warning: Hsl(40., 90., 60.),
};

const LIGHT: Tokens = Tokens {
    background: Hsl(0., 0., 100.),
    foreground: Hsl(222.2, 84., 4.9),
    muted_foreground: Hsl(215.4, 16.3, 34.),
    rule: Hsl(220., 13., 82.),
    code_background: Hsl(220., 14., 96.),
    accent_ink: Hsl(142., 62., 30.),
    accent_deep: Hsl(142., 64., 24.),
    on_accent: Hsl(0., 0., 100.),
    danger: Hsl(0., 72., 40.),
    warning: Hsl(32., 90., 30.),
};

/// Lay the brand's colours over one scheme: with `None` whichever the system is in,
/// which is what the app does, or the one named, which only pictures of the window
/// do. Called when the window opens and again whenever the system setting changes.
pub fn apply(dark: Option<bool>, window: &mut Window, cx: &mut App) {
    match dark {
        None => Theme::sync_system_appearance(Some(window), cx),
        Some(true) => Theme::change(ThemeMode::Dark, Some(window), cx),
        Some(false) => Theme::change(ThemeMode::Light, Some(window), cx),
    }
    let tokens = if cx.theme().is_dark() { &DARK } else { &LIGHT };
    let background = tokens.background.colour();
    let foreground = tokens.foreground.colour();
    let muted = tokens.muted_foreground.colour();
    let rule = tokens.rule.colour();
    let panel = tokens.code_background.colour();
    let accent = tokens.accent_ink.colour();
    let accent_deep = tokens.accent_deep.colour();
    let on_accent = tokens.on_accent.colour();

    Theme::update(cx, |theme| {
        // Surfaces and text.
        theme.background = background;
        theme.foreground = foreground;
        theme.muted = panel;
        theme.muted_foreground = muted;
        theme.popover = background;
        theme.popover_foreground = foreground;
        theme.title_bar = panel;
        theme.title_bar_border = rule;
        theme.tab_bar = panel;
        theme.tab = panel;
        theme.tab_active = background;
        theme.tab_foreground = muted;
        theme.tab_active_foreground = foreground;

        // Lines.
        theme.border = rule;
        theme.input = rule;

        // Quiet controls.
        theme.secondary = panel;
        theme.secondary_hover = rule.opacity(0.6);
        theme.secondary_active = rule;
        theme.secondary_foreground = foreground;
        theme.accent = rule.opacity(0.45);
        theme.accent_foreground = foreground;
        theme.list_hover = rule.opacity(0.3);
        theme.list_active = accent.opacity(0.14);
        theme.list_active_border = accent;

        // The one accent.
        theme.primary = accent;
        theme.primary_hover = accent_deep;
        theme.primary_active = accent_deep;
        theme.primary_foreground = on_accent;
        theme.button_primary = accent;
        theme.button_primary_hover = accent_deep;
        theme.button_primary_active = accent_deep;
        theme.button_primary_foreground = on_accent;
        theme.ring = accent;
        theme.link = accent;
        theme.link_hover = accent_deep;
        theme.link_active = accent_deep;
        theme.progress_bar = accent;
        theme.caret = foreground;
        theme.selection = accent.opacity(0.28);

        // States.
        theme.success = accent;
        theme.danger = tokens.danger.colour();
        theme.warning = tokens.warning.colour();
        theme.info = muted;
    });
    window.refresh();
}

#[cfg(test)]
mod tests {
    use gpui::Rgba;

    use super::*;

    /// The WCAG relative luminance of a colour.
    fn luminance(colour: Hsl) -> f32 {
        let rgb = Rgba::from(colour.colour());
        let channel = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
    }

    fn contrast(a: Hsl, b: Hsl) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_can_be_read_in_both_schemes() {
        for (name, tokens) in [("dark", &DARK), ("light", &LIGHT)] {
            for ground in [tokens.background, tokens.code_background] {
                for (what, text) in [
                    ("text", tokens.foreground),
                    ("muted text", tokens.muted_foreground),
                    ("accent text", tokens.accent_ink),
                    ("error text", tokens.danger),
                    ("warning text", tokens.warning),
                ] {
                    let ratio = contrast(text, ground);
                    assert!(ratio >= 4.5, "{name}: {what} is {ratio:.2} to 1");
                }
            }
            let on_button = contrast(tokens.on_accent, tokens.accent_ink);
            assert!(
                on_button >= 4.5,
                "{name}: button text is {on_button:.2} to 1"
            );
        }
    }
}
