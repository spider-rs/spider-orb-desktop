//! What the window shows of updates: a line at the right of the title bar, and a part of
//! the About dialog. The work is in the `orb_update` crate.

use gpui::{
    AnyElement, App, Global, IntoElement as _, ParentElement as _, Styled as _, Window, div,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::link::Link;
use gpui_component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use orb_update::{RELEASES, Status, Updater};

/// The app's one updater, when it runs one. Tests and picture runs do not.
pub struct AppUpdater(pub Updater);

impl Global for AppUpdater {}

pub fn updater(cx: &App) -> Option<Updater> {
    cx.try_global::<AppUpdater>().map(|global| global.0.clone())
}

/// Whether a status is worth a line in the title bar. A check the person asked for
/// shows each step. One the app ran by itself shows only what the person can act on.
pub fn worth_showing(status: &Status, asked: bool) -> bool {
    match status {
        Status::Ready { .. } | Status::Manual { .. } | Status::Installed { .. } => true,
        Status::Checking | Status::Downloading { .. } | Status::UpToDate | Status::Failed(_) => {
            asked
        }
        Status::Idle => false,
    }
}

/// The words for a status, as a sentence.
pub fn words(status: &Status) -> String {
    match status {
        Status::Idle => "Updates are checked every few hours.".into(),
        Status::Checking => "Checking for updates…".into(),
        Status::UpToDate => "Spider Orb is up to date.".into(),
        Status::Downloading { version, percent } => {
            format!("Downloading version {version}… {percent}%")
        }
        Status::Ready { version, .. } => format!("Version {version} is ready."),
        Status::Manual { version, why } => format!("Version {version} is out. {why}"),
        Status::Installed { version } => {
            format!("Version {version} is installed and opens at the next start.")
        }
        Status::Failed(why) => format!("Could not update: {why}"),
    }
}

/// The line at the right of the title bar. `restart` puts a ready update in place.
pub fn title_line(
    status: &Status,
    restart: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let line = h_flex().gap_2().items_center().text_xs().pr_3();
    match status {
        Status::Ready { .. } => line
            .child(words(status))
            .child(
                Button::new("restart-to-update")
                    .primary()
                    .xsmall()
                    .label("Restart to update")
                    .on_click(move |_, window, cx| restart(window, cx)),
            )
            .into_any_element(),
        Status::Manual { version, .. } => line
            .text_color(theme.muted_foreground)
            .child(format!("Version {version} is out."))
            .child(
                Link::new("download-update")
                    .href(RELEASES)
                    .child("Download"),
            )
            .into_any_element(),
        Status::Failed(_) => line
            .text_color(theme.danger)
            .child(words(status))
            .into_any_element(),
        _ => line
            .text_color(theme.muted_foreground)
            .child(words(status))
            .into_any_element(),
    }
}

/// The About dialog's part: where updates stand, a way to check, and the switch.
pub fn about_part(updater: &Updater, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let check = updater.clone();
    let switch = updater.clone();
    v_flex()
        .gap_2()
        .pt_2()
        .child(
            div()
                .text_sm()
                .text_color(muted)
                .child(words(&updater.status())),
        )
        .child(
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    Button::new("check-for-updates")
                        .small()
                        .label("Check for updates")
                        .on_click(move |_, _, _| check.check_now()),
                )
                .child(
                    Checkbox::new("install-updates")
                        .label("Install updates by themselves")
                        .checked(updater.auto())
                        .on_click(move |checked, window, _| {
                            switch.set_auto(*checked);
                            window.refresh();
                        }),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use orb_update::Version;

    #[test]
    fn a_check_the_app_ran_by_itself_shows_only_what_the_person_can_act_on() {
        let version = Version([0, 3, 0]);
        let ready = Status::Ready {
            version,
            notes: String::new(),
        };
        for quiet in [
            Status::Idle,
            Status::Checking,
            Status::UpToDate,
            Status::Failed("x".into()),
        ] {
            assert!(!worth_showing(&quiet, false), "{quiet:?}");
        }
        assert!(worth_showing(&ready, false));
        assert!(worth_showing(&Status::UpToDate, true));
        assert_eq!(words(&ready), "Version 0.3.0 is ready.");
    }
}
