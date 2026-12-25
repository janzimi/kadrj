//! Bridge between `iced` keyboard physical scan codes / mouse events and `kadrj_viewer::Keymap`.

use iced::keyboard::Modifiers as IcedModifiers;
use iced::keyboard::key::{Code, Physical};
use iced::mouse::Button as IcedMouseButton;
use kadrj_viewer::{Modifiers, MouseButton, PhysicalKey};

#[must_use]
pub fn map_modifiers(mods: IcedModifiers) -> Modifiers {
    Modifiers {
        ctrl: mods.control(),
        shift: mods.shift(),
        alt: mods.alt(),
    }
}

#[must_use]
pub const fn map_mouse_button(button: IcedMouseButton) -> Option<MouseButton> {
    match button {
        IcedMouseButton::Left => Some(MouseButton::Left),
        IcedMouseButton::Right => Some(MouseButton::Right),
        IcedMouseButton::Middle => Some(MouseButton::Middle),
        IcedMouseButton::Back => Some(MouseButton::Back),
        IcedMouseButton::Forward => Some(MouseButton::Forward),
        IcedMouseButton::Other(_) => None,
    }
}

#[must_use]
pub const fn map_physical_key(physical: Physical) -> Option<PhysicalKey> {
    let Physical::Code(code) = physical else {
        return None;
    };
    match code {
        Code::KeyA => Some(PhysicalKey::KeyA),
        Code::KeyB => Some(PhysicalKey::KeyB),
        Code::KeyC => Some(PhysicalKey::KeyC),
        Code::KeyD => Some(PhysicalKey::KeyD),
        Code::KeyE => Some(PhysicalKey::KeyE),
        Code::KeyF => Some(PhysicalKey::KeyF),
        Code::KeyG => Some(PhysicalKey::KeyG),
        Code::KeyH => Some(PhysicalKey::KeyH),
        Code::KeyI => Some(PhysicalKey::KeyI),
        Code::KeyJ => Some(PhysicalKey::KeyJ),
        Code::KeyK => Some(PhysicalKey::KeyK),
        Code::KeyL => Some(PhysicalKey::KeyL),
        Code::KeyM => Some(PhysicalKey::KeyM),
        Code::KeyN => Some(PhysicalKey::KeyN),
        Code::KeyO => Some(PhysicalKey::KeyO),
        Code::KeyP => Some(PhysicalKey::KeyP),
        Code::KeyQ => Some(PhysicalKey::KeyQ),
        Code::KeyR => Some(PhysicalKey::KeyR),
        Code::KeyS => Some(PhysicalKey::KeyS),
        Code::KeyT => Some(PhysicalKey::KeyT),
        Code::KeyU => Some(PhysicalKey::KeyU),
        Code::KeyV => Some(PhysicalKey::KeyV),
        Code::KeyW => Some(PhysicalKey::KeyW),
        Code::KeyX => Some(PhysicalKey::KeyX),
        Code::KeyY => Some(PhysicalKey::KeyY),
        Code::KeyZ => Some(PhysicalKey::KeyZ),
        Code::Digit0 => Some(PhysicalKey::Digit0),
        Code::Digit1 => Some(PhysicalKey::Digit1),
        Code::Digit2 => Some(PhysicalKey::Digit2),
        Code::Digit3 => Some(PhysicalKey::Digit3),
        Code::Digit4 => Some(PhysicalKey::Digit4),
        Code::Digit5 => Some(PhysicalKey::Digit5),
        Code::Digit6 => Some(PhysicalKey::Digit6),
        Code::Digit7 => Some(PhysicalKey::Digit7),
        Code::Digit8 => Some(PhysicalKey::Digit8),
        Code::Digit9 => Some(PhysicalKey::Digit9),
        Code::ArrowLeft => Some(PhysicalKey::ArrowLeft),
        Code::ArrowRight => Some(PhysicalKey::ArrowRight),
        Code::ArrowUp => Some(PhysicalKey::ArrowUp),
        Code::ArrowDown => Some(PhysicalKey::ArrowDown),
        Code::Space => Some(PhysicalKey::Space),
        Code::Enter | Code::NumpadEnter => Some(PhysicalKey::Enter),
        Code::Escape => Some(PhysicalKey::Escape),
        Code::Tab => Some(PhysicalKey::Tab),
        Code::Backspace => Some(PhysicalKey::Backspace),
        Code::Delete => Some(PhysicalKey::Delete),
        Code::Home => Some(PhysicalKey::Home),
        Code::End => Some(PhysicalKey::End),
        Code::PageUp => Some(PhysicalKey::PageUp),
        Code::PageDown => Some(PhysicalKey::PageDown),
        Code::Minus => Some(PhysicalKey::Minus),
        Code::Equal => Some(PhysicalKey::Equal),
        Code::Comma => Some(PhysicalKey::Comma),
        Code::Period => Some(PhysicalKey::Period),
        Code::NumpadAdd => Some(PhysicalKey::NumpadAdd),
        Code::NumpadSubtract => Some(PhysicalKey::NumpadSubtract),
        Code::Numpad0 => Some(PhysicalKey::Numpad0),
        Code::F1 => Some(PhysicalKey::F1),
        Code::F2 => Some(PhysicalKey::F2),
        Code::F3 => Some(PhysicalKey::F3),
        Code::F4 => Some(PhysicalKey::F4),
        Code::F5 => Some(PhysicalKey::F5),
        Code::F6 => Some(PhysicalKey::F6),
        Code::F7 => Some(PhysicalKey::F7),
        Code::F8 => Some(PhysicalKey::F8),
        Code::F9 => Some(PhysicalKey::F9),
        Code::F10 => Some(PhysicalKey::F10),
        Code::F11 => Some(PhysicalKey::F11),
        Code::F12 => Some(PhysicalKey::F12),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::{Code, Physical};
    use kadrj_viewer::PhysicalKey;

    use super::map_physical_key;

    #[test]
    fn maps_layout_independent_scan_codes() {
        assert_eq!(
            map_physical_key(Physical::Code(Code::KeyC)),
            Some(PhysicalKey::KeyC)
        );
        assert_eq!(
            map_physical_key(Physical::Code(Code::F11)),
            Some(PhysicalKey::F11)
        );
        assert_eq!(
            map_physical_key(Physical::Code(Code::ArrowRight)),
            Some(PhysicalKey::ArrowRight)
        );
        assert_eq!(
            map_physical_key(Physical::Code(Code::NumpadEnter)),
            Some(PhysicalKey::Enter)
        );
    }
}
