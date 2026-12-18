//! From the window to the remote page: where a click lands, how far a wheel turn
//! scrolls, and which key was pressed. No window code, so all of it is tested here.

use orb_core::Command;

/// A rectangle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where the picture sits inside the area it is given, and how much it was scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The picture as drawn, in window pixels.
    pub drawn: Area,
    /// Window pixels for each CSS pixel of the remote page.
    pub scale: f64,
}

/// Fit a page of `page_width` by `page_height` CSS pixels into `area`, whole and with
/// its shape kept. What is left over is split evenly between the two sides. `None`
/// when either has no size.
pub fn fit(area: Area, page_width: u32, page_height: u32) -> Option<Fit> {
    let (page_width, page_height) = (f64::from(page_width), f64::from(page_height));
    if page_width <= 0. || page_height <= 0. || area.width <= 0. || area.height <= 0. {
        return None;
    }
    let scale = (area.width / page_width).min(area.height / page_height);
    let (width, height) = (page_width * scale, page_height * scale);
    Some(Fit {
        drawn: Area {
            x: area.x + (area.width - width) / 2.,
            y: area.y + (area.height - height) / 2.,
            width,
            height,
        },
        scale,
    })
}

impl Fit {
    /// The page position under a window position, in CSS pixels. `None` for a
    /// position on the bars beside the picture or outside the area.
    pub fn to_page(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (left, top) = (x - self.drawn.x, y - self.drawn.y);
        if left < 0. || top < 0. || left >= self.drawn.width || top >= self.drawn.height {
            return None;
        }
        Some((left / self.scale, top / self.scale))
    }

    /// A wheel movement in window pixels as a page scroll in CSS pixels. The window
    /// reports how far the content moves, and a page scrolls the other way.
    pub fn to_scroll(self, dx: f64, dy: f64) -> (f64, f64) {
        (-dx / self.scale, -dy / self.scale)
    }
}

/// The DOM name of a key the window names differently.
fn named(key: &str) -> Option<&'static str> {
    Some(match key {
        "enter" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "escape" => "Escape",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        _ => return None,
    })
}

/// The command for one key press on the picture. `key` is the window's name for the
/// key and `typed` the text it would type. A press with the command or control key
/// held belongs to the app's own shortcuts, so it gives nothing.
pub fn key_command(key: &str, typed: Option<&str>, shortcut: bool) -> Option<Command> {
    if shortcut {
        return None;
    }
    if let Some(name) = named(key) {
        return Some(Command::Key(name.to_owned()));
    }
    if key == "space" {
        return Some(Command::Type(" ".to_owned()));
    }
    let text = typed.or_else(|| (key.chars().count() == 1).then_some(key))?;
    (!text.is_empty() && !text.chars().any(char::is_control))
        .then(|| Command::Type(text.to_owned()))
}

/// The narrowest page the remote browser is asked for. Sites lay themselves out by
/// width, so a small window still gets the layout a desktop browser would.
pub const PAGE_WIDTH: f64 = 1280.;
const PAGE_HEIGHT: (f64, f64) = (320., 4000.);

/// The size to ask the remote browser for so that its picture fills `area` with no
/// bars: the area's own shape, at least [`PAGE_WIDTH`] wide. `None` when the area
/// has no size yet.
pub fn page_size(area: Area) -> Option<(u32, u32)> {
    if area.width < 1. || area.height < 1. {
        return None;
    }
    let scale = (PAGE_WIDTH / area.width).max(1.);
    let width = (area.width * scale).round();
    let height = (area.height * scale)
        .round()
        .clamp(PAGE_HEIGHT.0, PAGE_HEIGHT.1);
    Some((width as u32, height as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_takes_the_shape_of_its_area() {
        let area = |width, height| Area {
            x: 232.,
            y: 78.,
            width,
            height,
        };
        // Narrower than a desktop page: keep the width, and match the shape.
        assert_eq!(page_size(area(640., 700.)), Some((1280, 1400)));
        // Wider: one page pixel for each window pixel.
        assert_eq!(page_size(area(1600., 900.)), Some((1600, 900)));
        // The picture then fits with nothing left over.
        let fit = fit(area(640., 700.), 1280, 1400).unwrap();
        assert_eq!(fit.drawn, area(640., 700.));
        // A sliver of an area does not ask for an endless page.
        assert_eq!(page_size(area(100., 2000.)), Some((1280, 4000)));
        assert_eq!(page_size(area(0., 700.)), None);
    }

    const AREA: Area = Area {
        x: 100.,
        y: 50.,
        width: 800.,
        height: 600.,
    };

    #[test]
    fn a_wide_page_gets_bars_above_and_below() {
        // 1600 by 800 into 800 by 600: half size, 400 tall, 100 left over each side.
        let fit = fit(AREA, 1600, 800).unwrap();
        assert_eq!(fit.scale, 0.5);
        assert_eq!(
            fit.drawn,
            Area {
                x: 100.,
                y: 150.,
                width: 800.,
                height: 400.
            }
        );
    }

    #[test]
    fn a_tall_page_gets_bars_left_and_right() {
        // 400 by 1200 into 800 by 600: half size, 200 wide, 300 left over each side.
        let fit = fit(AREA, 400, 1200).unwrap();
        assert_eq!(fit.scale, 0.5);
        assert_eq!(
            fit.drawn,
            Area {
                x: 400.,
                y: 50.,
                width: 200.,
                height: 600.
            }
        );
    }

    #[test]
    fn a_small_page_is_scaled_up_to_fill() {
        let fit = fit(AREA, 400, 300).unwrap();
        assert_eq!(fit.scale, 2.);
        assert_eq!(fit.drawn, AREA);
    }

    #[test]
    fn nothing_fits_when_a_size_is_missing() {
        assert_eq!(fit(AREA, 0, 800), None);
        assert_eq!(fit(AREA, 800, 0), None);
        let flat = Area { height: 0., ..AREA };
        assert_eq!(fit(flat, 800, 600), None);
    }

    #[test]
    fn a_click_maps_to_css_pixels() {
        let fit = fit(AREA, 1600, 800).unwrap();
        // The picture's top left corner, its centre, and just inside its far corner.
        assert_eq!(fit.to_page(100., 150.), Some((0., 0.)));
        assert_eq!(fit.to_page(500., 350.), Some((800., 400.)));
        let (x, y) = fit.to_page(899.5, 549.5).unwrap();
        assert!((x - 1599.).abs() < 1e-9 && (y - 799.).abs() < 1e-9);
    }

    #[test]
    fn a_click_outside_the_picture_is_ignored() {
        let fit = fit(AREA, 1600, 800).unwrap();
        // On the bar above, on the bar below, left of the area, and on the far edges.
        assert_eq!(fit.to_page(500., 149.), None);
        assert_eq!(fit.to_page(500., 551.), None);
        assert_eq!(fit.to_page(99., 350.), None);
        assert_eq!(fit.to_page(900., 350.), None);
        assert_eq!(fit.to_page(500., 550.), None);
    }

    #[test]
    fn a_wheel_turn_scrolls_the_page_the_other_way_at_page_scale() {
        let fit = fit(AREA, 1600, 800).unwrap();
        assert_eq!(fit.to_scroll(0., -30.), (0., 60.));
        assert_eq!(fit.to_scroll(10., 5.), (-20., -10.));
    }

    #[test]
    fn named_keys_go_by_their_dom_names() {
        for (key, name) in [
            ("enter", "Enter"),
            ("tab", "Tab"),
            ("backspace", "Backspace"),
            ("escape", "Escape"),
            ("left", "ArrowLeft"),
            ("right", "ArrowRight"),
            ("up", "ArrowUp"),
            ("down", "ArrowDown"),
            ("delete", "Delete"),
            ("pagedown", "PageDown"),
        ] {
            assert_eq!(
                key_command(key, None, false),
                Some(Command::Key(name.to_owned())),
                "{key}"
            );
        }
        // Enter types a line break in a text field, and is still sent as the key.
        assert_eq!(
            key_command("enter", Some("\n"), false),
            Some(Command::Key("Enter".to_owned()))
        );
    }

    #[test]
    fn printable_keys_are_typed() {
        assert_eq!(
            key_command("a", Some("a"), false),
            Some(Command::Type("a".to_owned()))
        );
        assert_eq!(
            key_command("a", Some("A"), false),
            Some(Command::Type("A".to_owned()))
        );
        assert_eq!(
            key_command("e", Some("é"), false),
            Some(Command::Type("é".to_owned()))
        );
        assert_eq!(
            key_command("space", Some(" "), false),
            Some(Command::Type(" ".to_owned()))
        );
        assert_eq!(
            key_command("7", None, false),
            Some(Command::Type("7".to_owned()))
        );
    }

    #[test]
    fn shortcuts_and_keys_without_text_send_nothing() {
        assert_eq!(key_command("l", Some("l"), true), None);
        assert_eq!(key_command("enter", None, true), None);
        assert_eq!(key_command("f5", None, false), None);
        assert_eq!(key_command("shift", None, false), None);
        assert_eq!(key_command("x", Some("\u{7f}"), false), None);
    }
}
