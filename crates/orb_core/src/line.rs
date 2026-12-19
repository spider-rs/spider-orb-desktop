//! What a session has been asked to do and has not started on, oldest first.
//!
//! A hand on a wheel sends far more than a remote page can answer one at a time, so
//! movements that wait together are put together here.

use std::collections::VecDeque;

use crate::entry::Msg;
use crate::{Command, OrbError};

/// Which part of a session's work a message belongs to. Each runs beside the others,
/// so a page that loads slowly does not hold up a click, nor a click a new address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Takes the session to another page.
    Load,
    /// Something a person does on the page.
    Input,
    /// How the page is shown. Never left out, whatever the page does.
    Setting,
    /// A question with an answer.
    Read,
}

fn kind(message: &Msg) -> Kind {
    match message {
        Msg::Request(..) => Kind::Read,
        Msg::Command(command) | Msg::Run(command, _) => match command {
            Command::Navigate(_) | Command::Back | Command::Forward | Command::Reload => Kind::Load,
            Command::Resize { .. } | Command::SetLive(_) | Command::Stop | Command::Close => {
                Kind::Setting
            }
            Command::Click { .. }
            | Command::DoubleClick { .. }
            | Command::Hover { .. }
            | Command::Type(_)
            | Command::Key(_)
            | Command::Scroll { .. } => Kind::Input,
        },
    }
}

/// What whoever waits for a command hears when something sent later took its place.
pub(crate) fn left_out() -> OrbError {
    OrbError::Other("It was left out, because the session went on to something newer.".into())
}

pub(crate) struct Line(VecDeque<Msg>);

impl Line {
    pub(crate) fn new(waiting: VecDeque<Msg>) -> Self {
        Self(waiting)
    }

    /// Add a message at the end. A movement, a size or a switch that follows another
    /// of its kind joins it, since only where they lead matters. Typed text is never
    /// joined: a page may move on after each character.
    pub(crate) fn push(&mut self, message: Msg) {
        // A wheel turned while the pointer moves sends a movement, a turn, a movement, a
        // turn. Those at the end of the line are looked through together, so each new
        // one still finds its kind and the line stays two long.
        if let Msg::Command(next @ (Command::Scroll { .. } | Command::Hover { .. })) = &message {
            let moving = |message: &Msg| {
                matches!(
                    message,
                    Msg::Command(Command::Scroll { .. } | Command::Hover { .. })
                )
            };
            for waiting in self.0.iter_mut().rev().take_while(|waiting| moving(waiting)) {
                let Msg::Command(waiting) = waiting else {
                    break;
                };
                match (&mut *waiting, next) {
                    (Command::Scroll { dx, dy }, Command::Scroll { dx: x, dy: y }) => {
                        *dx += x;
                        *dy += y;
                        return;
                    }
                    (Command::Hover { .. }, Command::Hover { .. }) => {
                        *waiting = next.clone();
                        return;
                    }
                    _ => {}
                }
            }
        }
        if let (Some(Msg::Command(last)), Msg::Command(next)) = (self.0.back_mut(), &message) {
            match (&mut *last, next) {
                (Command::Resize { .. }, Command::Resize { .. })
                | (Command::SetLive(_), Command::SetLive(_)) => {
                    *last = next.clone();
                    return;
                }
                _ => {}
            }
        }
        self.0.push_back(message);
    }

    pub(crate) fn next(&self) -> Option<Kind> {
        self.0.front().map(kind)
    }

    pub(crate) fn pop(&mut self) -> Option<Msg> {
        self.0.pop_front()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Leave out the input that waits ahead of the next load or question. It was
    /// meant for a page as it looked then. Returns how many clicks and keys that was;
    /// pointer movements are not counted, since nobody misses one.
    pub(crate) fn drop_input(&mut self) -> usize {
        let ahead = self
            .0
            .iter()
            .position(|message| matches!(kind(message), Kind::Load | Kind::Read))
            .unwrap_or(self.0.len());
        let after = self.0.split_off(ahead);
        let mut dropped = 0;
        for message in std::mem::take(&mut self.0) {
            match message {
                message if kind(&message) != Kind::Input => self.0.push_back(message),
                Msg::Command(Command::Hover { .. }) => {}
                message => {
                    dropped += 1;
                    if let Msg::Run(_, reply) = message {
                        let _ = reply.send(Err(left_out()));
                    }
                }
            }
        }
        self.0.extend(after);
        dropped
    }

    /// Where the next load stands, when only input and settings are ahead of it.
    fn coming_load(&self) -> Option<usize> {
        let at = self
            .0
            .iter()
            .position(|message| matches!(kind(message), Kind::Load | Kind::Read))?;
        (kind(&self.0[at]) == Kind::Load).then_some(at)
    }

    /// Whether a load waits behind nothing but input and settings.
    pub(crate) fn load_is_coming(&self) -> bool {
        self.coming_load().is_some()
    }

    /// Leave out that load. True when there was one. Whoever waits for it is told.
    pub(crate) fn drop_load(&mut self) -> bool {
        let load = self.coming_load().and_then(|at| self.0.remove(at));
        match load {
            Some(Msg::Run(_, reply)) => {
                let _ = reply.send(Err(left_out()));
                true
            }
            other => other.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Request;

    fn line(commands: impl IntoIterator<Item = Command>) -> Line {
        let mut line = Line::new(VecDeque::new());
        for command in commands {
            line.push(Msg::Command(command));
        }
        line
    }

    fn commands(mut line: Line) -> Vec<Command> {
        std::iter::from_fn(|| line.pop())
            .filter_map(|message| match message {
                Msg::Command(command) => Some(command),
                Msg::Run(..) | Msg::Request(..) => None,
            })
            .collect()
    }

    #[test]
    fn wheel_turns_that_wait_together_become_one() {
        let turn = Command::Scroll { dx: 1., dy: 30. };
        let click = Command::Click { x: 5., y: 5. };
        let line = line([
            turn.clone(),
            turn.clone(),
            turn.clone(),
            click.clone(),
            turn,
        ]);
        assert_eq!(
            commands(line),
            [
                Command::Scroll { dx: 3., dy: 90. },
                click,
                Command::Scroll { dx: 1., dy: 30. }
            ]
        );
    }

    #[test]
    fn a_wheel_turned_while_the_pointer_moves_stays_two_long() {
        let line = line([
            Command::Hover { x: 1., y: 1. },
            Command::Scroll { dx: 0., dy: 30. },
            Command::Hover { x: 2., y: 2. },
            Command::Scroll { dx: 0., dy: 30. },
            Command::Hover { x: 3., y: 3. },
            Command::Scroll { dx: 0., dy: 30. },
        ]);
        assert_eq!(
            commands(line),
            [
                Command::Hover { x: 3., y: 3. },
                Command::Scroll { dx: 0., dy: 90. }
            ]
        );
    }

    #[test]
    fn only_the_last_position_size_and_switch_count() {
        let line = line([
            Command::Hover { x: 1., y: 1. },
            Command::Hover { x: 2., y: 2. },
            Command::SetLive(false),
            Command::SetLive(true),
        ]);
        assert_eq!(
            commands(line),
            [Command::Hover { x: 2., y: 2. }, Command::SetLive(true)]
        );
    }

    #[test]
    fn typed_text_is_never_joined() {
        let typed = || Command::Type("1".into());
        assert_eq!(commands(line([typed(), typed()])).len(), 2);
    }

    #[test]
    fn dropping_input_keeps_settings_and_whatever_follows_a_load_or_question() {
        let click = Command::Click { x: 5., y: 5. };
        let mut waiting = line([
            click.clone(),
            Command::Hover { x: 1., y: 1. },
            Command::SetLive(false),
            Command::Key("Enter".into()),
        ]);
        let (reply, _answer) = tokio::sync::oneshot::channel();
        waiting.push(Msg::Request(Request::Html, reply));
        waiting.push(Msg::Command(click.clone()));
        assert_eq!(waiting.drop_input(), 2);
        assert_eq!(commands(waiting), [Command::SetLive(false), click]);
    }

    #[test]
    fn a_load_behind_input_can_be_dropped_but_not_one_behind_a_question() {
        let go = || Command::Navigate("a.test".into());
        let key = Command::Key("a".into());
        let mut waiting = line([key.clone(), go()]);
        assert!(waiting.load_is_coming());
        assert!(waiting.drop_load());
        assert!(!waiting.load_is_coming());
        assert_eq!(commands(waiting), [key]);

        let (reply, _answer) = tokio::sync::oneshot::channel();
        let mut waiting = line([]);
        waiting.push(Msg::Request(Request::Html, reply));
        waiting.push(Msg::Command(go()));
        assert!(!waiting.load_is_coming());
        assert!(!waiting.drop_load());
    }
}
