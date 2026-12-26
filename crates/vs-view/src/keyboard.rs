use std::collections::HashSet;

use vs_api::TransitionKind;
use vs_hand::{Action, Key};
use winit::event::ElementState;
use winit::keyboard::{KeyCode, ModifiersState};

/// The keyboard as the window knows it. A key does something once, when it is pressed for this window.
#[derive(Default)]
pub(crate) struct Keyboard {
    down: HashSet<KeyCode>,
    held: ModifiersState,
}

impl Keyboard {
    pub(crate) fn hold(&mut self, held: ModifiersState) {
        self.held = held;
    }

    /// What the operator wants with it. `was_down` is a key that was pressed before the window got the
    /// keyboard: the press was for somebody else, and what follows of it is no new one.
    pub(crate) fn turn(
        &mut self,
        code: KeyCode,
        state: ElementState,
        was_down: bool,
    ) -> Option<Key> {
        if state == ElementState::Released {
            self.down.remove(&code);
            return None;
        }
        let is_new = self.down.insert(code) && !was_down;
        // With Ctrl, Alt or Super it belongs to the desktop.
        let is_ours = self.held.difference(ModifiersState::SHIFT).is_empty();
        if is_new && is_ours {
            key(code, self.held.shift_key())
        } else {
            None
        }
    }
}

/// The keys by their place, so that the row of digits works also on a Slovak keyboard.
fn key(code: KeyCode, is_shift: bool) -> Option<Key> {
    let camera = |number| Key::Camera {
        number,
        program: is_shift,
    };
    Some(match code {
        KeyCode::Digit1 | KeyCode::Numpad1 => camera(1),
        KeyCode::Digit2 | KeyCode::Numpad2 => camera(2),
        KeyCode::Digit3 | KeyCode::Numpad3 => camera(3),
        KeyCode::Digit4 | KeyCode::Numpad4 => camera(4),
        KeyCode::Digit5 | KeyCode::Numpad5 => camera(5),
        KeyCode::Digit6 | KeyCode::Numpad6 => camera(6),
        KeyCode::Digit7 | KeyCode::Numpad7 => camera(7),
        KeyCode::Digit8 | KeyCode::Numpad8 => camera(8),
        KeyCode::Digit9 | KeyCode::Numpad9 => camera(9),
        KeyCode::Space => Key::Action(Action::Take(TransitionKind::Cut)),
        KeyCode::Enter | KeyCode::NumpadEnter => Key::Action(Action::Take(TransitionKind::Fade)),
        KeyCode::KeyP => Key::Action(Action::Cg("presenter".into())),
        KeyCode::KeyS => Key::Action(Action::Cg("sp-program".into())),
        KeyCode::KeyM => Key::Action(Action::ChooseModeratori),
        KeyCode::Escape => Key::Cancel,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_pressed_once() {
        use ElementState::{Pressed, Released};
        let space = Some(Key::Action(Action::Take(TransitionKind::Cut)));
        let mut keyboard = Keyboard::default();
        let mut turn = |state, was_down| keyboard.turn(KeyCode::Space, state, was_down);
        assert_eq!(turn(Pressed, false), space);
        assert_eq!(turn(Pressed, false), None, "it is held");
        assert_eq!(turn(Released, false), None);
        assert_eq!(turn(Pressed, false), space);
        assert_eq!(turn(Released, true), None);
        // It was down when the window got the keyboard, and then X repeats it.
        assert_eq!(turn(Pressed, true), None);
        assert_eq!(turn(Pressed, false), None);
        assert_eq!(turn(Released, false), None);
        assert_eq!(turn(Pressed, false), space);
    }

    #[test]
    fn a_key_with_control_is_not_ours() {
        let mut keyboard = Keyboard::default();
        let mut with = |held| {
            keyboard.hold(held);
            let pressed = keyboard.turn(KeyCode::Digit2, ElementState::Pressed, false);
            keyboard.turn(KeyCode::Digit2, ElementState::Released, false);
            pressed
        };
        let camera = |program| Some(Key::Camera { number: 2, program });
        for others in [
            ModifiersState::CONTROL,
            ModifiersState::ALT,
            ModifiersState::SUPER,
        ] {
            assert_eq!(with(others), None);
            assert_eq!(with(others | ModifiersState::SHIFT), None);
        }
        assert_eq!(with(ModifiersState::empty()), camera(false));
        assert_eq!(with(ModifiersState::SHIFT), camera(true));
    }

    #[test]
    fn every_key_has_its_meaning() {
        let digits = [
            (KeyCode::Digit1, KeyCode::Numpad1),
            (KeyCode::Digit2, KeyCode::Numpad2),
            (KeyCode::Digit3, KeyCode::Numpad3),
            (KeyCode::Digit4, KeyCode::Numpad4),
            (KeyCode::Digit5, KeyCode::Numpad5),
            (KeyCode::Digit6, KeyCode::Numpad6),
            (KeyCode::Digit7, KeyCode::Numpad7),
            (KeyCode::Digit8, KeyCode::Numpad8),
            (KeyCode::Digit9, KeyCode::Numpad9),
        ];
        for (n, (digit, numpad)) in digits.into_iter().enumerate() {
            for program in [false, true] {
                let number = n + 1;
                let wanted = Some(Key::Camera { number, program });
                assert_eq!(
                    [key(digit, program), key(numpad, program)],
                    [wanted.clone(), wanted]
                );
            }
        }
        for (code, wanted) in [
            (KeyCode::Space, Action::Take(TransitionKind::Cut)),
            (KeyCode::Enter, Action::Take(TransitionKind::Fade)),
            (KeyCode::NumpadEnter, Action::Take(TransitionKind::Fade)),
            (KeyCode::KeyP, Action::Cg("presenter".into())),
            (KeyCode::KeyS, Action::Cg("sp-program".into())),
            (KeyCode::KeyM, Action::ChooseModeratori),
        ] {
            assert_eq!(key(code, false), Some(Key::Action(wanted)));
        }
        assert_eq!(key(KeyCode::Escape, false), Some(Key::Cancel));
        assert_eq!(key(KeyCode::KeyX, false), None);
    }
}
