//! Two-layer input keymap (`Ordinary` + `Contextual` by `InputMode`) with physical scan codes,
//! full mouse/modifier/chord customization, conflict detection, and `KadrJ` / `PicView` presets.

use std::collections::BTreeMap;
use std::fmt;

use kadrj_platform::{
    KeymapConfig, KeymapPreset, MAX_BINDINGS_PER_ACTION, ViewerConfig, WheelAction,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputMode {
    Viewer,
    Pdf,
    Fullscreen,
    Crop,
    Horizon,
    PdfTextSelect,
    Annotate,
}

impl InputMode {
    #[must_use]
    pub const fn is_exclusive_tool(self) -> bool {
        matches!(
            self,
            Self::Crop | Self::Horizon | Self::PdfTextSelect | Self::Annotate
        )
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Pdf => "pdf",
            Self::Fullscreen => "fullscreen",
            Self::Crop => "crop",
            Self::Horizon => "horizon",
            Self::PdfTextSelect => "pdf_text_select",
            Self::Annotate => "annotate",
        }
    }

    #[must_use]
    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "viewer" => Some(Self::Viewer),
            "pdf" => Some(Self::Pdf),
            "fullscreen" => Some(Self::Fullscreen),
            "crop" => Some(Self::Crop),
            "horizon" => Some(Self::Horizon),
            "pdf_text_select" => Some(Self::PdfTextSelect),
            "annotate" => Some(Self::Annotate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindingScope {
    Ordinary,
    Contextual(InputMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActionId {
    NextItem,
    PrevItem,
    NextFile,
    PrevFile,
    FirstItem,
    LastItem,
    ZoomIn,
    ZoomOut,
    ZoomResetFit,
    ZoomActual100,
    ZoomFitWidth,
    PanDrag,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
    ContextMenu,
    CycleBackdrop,
    ToggleFilmstrip,
    ToggleProperties,
    ToggleFullscreen,
    ToggleAlwaysOnTop,
    ToggleSlideshow,
    ToggleAnimationPause,
    OpenFile,
    CopyImage,
    PasteImage,
    Undo,
    Redo,
    Save,
    SaveAs,
    RotateLeft,
    RotateRight,
    FlipHorizontal,
    FlipVertical,
    OpenCropHorizon,
    ToggleAnnotate,
    OpenCompressResize,
    Print,
    ToggleBatchMode,
    PdfSearch,
    DeleteToTrash,
    OpenSettings,
    EscapeOrExit,
}

const ACTION_NAMES: &[(ActionId, &str)] = &[
    (ActionId::NextItem, "next_item"),
    (ActionId::PrevItem, "prev_item"),
    (ActionId::NextFile, "next_file"),
    (ActionId::PrevFile, "prev_file"),
    (ActionId::FirstItem, "first_item"),
    (ActionId::LastItem, "last_item"),
    (ActionId::ZoomIn, "zoom_in"),
    (ActionId::ZoomOut, "zoom_out"),
    (ActionId::ZoomResetFit, "zoom_reset_fit"),
    (ActionId::ZoomActual100, "zoom_actual_100"),
    (ActionId::ZoomFitWidth, "zoom_fit_width"),
    (ActionId::PanDrag, "pan_drag"),
    (ActionId::ScrollUp, "scroll_up"),
    (ActionId::ScrollDown, "scroll_down"),
    (ActionId::ScrollLeft, "scroll_left"),
    (ActionId::ScrollRight, "scroll_right"),
    (ActionId::ContextMenu, "context_menu"),
    (ActionId::CycleBackdrop, "cycle_backdrop"),
    (ActionId::ToggleFilmstrip, "toggle_filmstrip"),
    (ActionId::ToggleProperties, "toggle_properties"),
    (ActionId::ToggleFullscreen, "toggle_fullscreen"),
    (ActionId::ToggleAlwaysOnTop, "toggle_always_on_top"),
    (ActionId::ToggleSlideshow, "toggle_slideshow"),
    (ActionId::ToggleAnimationPause, "toggle_animation_pause"),
    (ActionId::OpenFile, "open_file"),
    (ActionId::CopyImage, "copy_image"),
    (ActionId::PasteImage, "paste_image"),
    (ActionId::Undo, "undo"),
    (ActionId::Redo, "redo"),
    (ActionId::Save, "save"),
    (ActionId::SaveAs, "save_as"),
    (ActionId::RotateLeft, "rot_left"),
    (ActionId::RotateRight, "rot_right"),
    (ActionId::FlipHorizontal, "flip_h"),
    (ActionId::FlipVertical, "flip_v"),
    (ActionId::OpenCropHorizon, "open_crop_horizon"),
    (ActionId::ToggleAnnotate, "toggle_annotate"),
    (ActionId::OpenCompressResize, "open_compress_resize"),
    (ActionId::Print, "print"),
    (ActionId::ToggleBatchMode, "toggle_batch_mode"),
    (ActionId::PdfSearch, "pdf_search"),
    (ActionId::DeleteToTrash, "delete_to_trash"),
    (ActionId::OpenSettings, "open_settings"),
    (ActionId::EscapeOrExit, "escape_or_exit"),
];

impl ActionId {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        ACTION_NAMES
            .iter()
            .find_map(|(id, name)| (*id == self).then_some(*name))
            .unwrap_or("unknown")
    }

    #[must_use]
    pub fn parse_str(value: &str) -> Option<Self> {
        let lower = value.trim().to_ascii_lowercase();
        ACTION_NAMES
            .iter()
            .find_map(|(id, name)| (*name == lower).then_some(*id))
    }

    pub fn all() -> impl Iterator<Item = Self> {
        ACTION_NAMES.iter().map(|(id, _)| *id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        shift: false,
        alt: false,
    };
    pub const CTRL_SHIFT: Self = Self {
        ctrl: true,
        shift: true,
        alt: false,
    };
    pub const SHIFT: Self = Self {
        ctrl: false,
        shift: true,
        alt: false,
    };
    pub const ALT: Self = Self {
        ctrl: false,
        shift: false,
        alt: true,
    };
}

/// Layout-independent physical keyboard scan codes (work identically in RU/EN layouts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PhysicalKey {
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Space,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Minus,
    Equal,
    Comma,
    Period,
    NumpadAdd,
    NumpadSubtract,
    Numpad0,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

const KEY_NAMES: &[(PhysicalKey, &str)] = &[
    (PhysicalKey::KeyA, "KeyA"),
    (PhysicalKey::KeyB, "KeyB"),
    (PhysicalKey::KeyC, "KeyC"),
    (PhysicalKey::KeyD, "KeyD"),
    (PhysicalKey::KeyE, "KeyE"),
    (PhysicalKey::KeyF, "KeyF"),
    (PhysicalKey::KeyG, "KeyG"),
    (PhysicalKey::KeyH, "KeyH"),
    (PhysicalKey::KeyI, "KeyI"),
    (PhysicalKey::KeyJ, "KeyJ"),
    (PhysicalKey::KeyK, "KeyK"),
    (PhysicalKey::KeyL, "KeyL"),
    (PhysicalKey::KeyM, "KeyM"),
    (PhysicalKey::KeyN, "KeyN"),
    (PhysicalKey::KeyO, "KeyO"),
    (PhysicalKey::KeyP, "KeyP"),
    (PhysicalKey::KeyQ, "KeyQ"),
    (PhysicalKey::KeyR, "KeyR"),
    (PhysicalKey::KeyS, "KeyS"),
    (PhysicalKey::KeyT, "KeyT"),
    (PhysicalKey::KeyU, "KeyU"),
    (PhysicalKey::KeyV, "KeyV"),
    (PhysicalKey::KeyW, "KeyW"),
    (PhysicalKey::KeyX, "KeyX"),
    (PhysicalKey::KeyY, "KeyY"),
    (PhysicalKey::KeyZ, "KeyZ"),
    (PhysicalKey::Digit0, "Digit0"),
    (PhysicalKey::Digit1, "Digit1"),
    (PhysicalKey::Digit2, "Digit2"),
    (PhysicalKey::Digit3, "Digit3"),
    (PhysicalKey::Digit4, "Digit4"),
    (PhysicalKey::Digit5, "Digit5"),
    (PhysicalKey::Digit6, "Digit6"),
    (PhysicalKey::Digit7, "Digit7"),
    (PhysicalKey::Digit8, "Digit8"),
    (PhysicalKey::Digit9, "Digit9"),
    (PhysicalKey::ArrowLeft, "ArrowLeft"),
    (PhysicalKey::ArrowRight, "ArrowRight"),
    (PhysicalKey::ArrowUp, "ArrowUp"),
    (PhysicalKey::ArrowDown, "ArrowDown"),
    (PhysicalKey::Space, "Space"),
    (PhysicalKey::Enter, "Enter"),
    (PhysicalKey::Escape, "Escape"),
    (PhysicalKey::Tab, "Tab"),
    (PhysicalKey::Backspace, "Backspace"),
    (PhysicalKey::Delete, "Delete"),
    (PhysicalKey::Home, "Home"),
    (PhysicalKey::End, "End"),
    (PhysicalKey::PageUp, "PageUp"),
    (PhysicalKey::PageDown, "PageDown"),
    (PhysicalKey::Minus, "Minus"),
    (PhysicalKey::Equal, "Equal"),
    (PhysicalKey::Comma, "Comma"),
    (PhysicalKey::Period, "Period"),
    (PhysicalKey::NumpadAdd, "NumpadAdd"),
    (PhysicalKey::NumpadSubtract, "NumpadSubtract"),
    (PhysicalKey::Numpad0, "Numpad0"),
    (PhysicalKey::F1, "F1"),
    (PhysicalKey::F2, "F2"),
    (PhysicalKey::F3, "F3"),
    (PhysicalKey::F4, "F4"),
    (PhysicalKey::F5, "F5"),
    (PhysicalKey::F6, "F6"),
    (PhysicalKey::F7, "F7"),
    (PhysicalKey::F8, "F8"),
    (PhysicalKey::F9, "F9"),
    (PhysicalKey::F10, "F10"),
    (PhysicalKey::F11, "F11"),
    (PhysicalKey::F12, "F12"),
];

impl PhysicalKey {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        KEY_NAMES
            .iter()
            .find_map(|(key, name)| (*key == self).then_some(*name))
            .unwrap_or("Unknown")
    }

    #[must_use]
    pub fn parse_str(value: &str) -> Option<Self> {
        KEY_NAMES
            .iter()
            .find_map(|(key, name)| name.eq_ignore_ascii_case(value.trim()).then_some(*key))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Middle => "Middle",
            Self::Back => "Back",
            Self::Forward => "Forward",
        }
    }

    #[must_use]
    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" | "lmb" => Some(Self::Left),
            "right" | "rmb" => Some(Self::Right),
            "middle" | "mmb" => Some(Self::Middle),
            "back" | "x1" => Some(Self::Back),
            "forward" | "x2" => Some(Self::Forward),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MouseInput {
    Click(MouseButton),
    DoubleClick(MouseButton),
    Drag(MouseButton),
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    ChordWheelUp(MouseButton),
    ChordWheelDown(MouseButton),
    SpaceLeftDrag,
}

impl MouseInput {
    #[must_use]
    pub fn format_token(self) -> String {
        match self {
            Self::Click(btn) => format!("Mouse:{}", btn.as_str()),
            Self::DoubleClick(btn) => format!("Mouse:Double{}", btn.as_str()),
            Self::Drag(btn) => format!("Mouse:Drag{}", btn.as_str()),
            Self::WheelUp => "Mouse:WheelUp".to_string(),
            Self::WheelDown => "Mouse:WheelDown".to_string(),
            Self::WheelLeft => "Mouse:WheelLeft".to_string(),
            Self::WheelRight => "Mouse:WheelRight".to_string(),
            Self::ChordWheelUp(btn) => format!("Mouse:{}+WheelUp", btn.as_str()),
            Self::ChordWheelDown(btn) => format!("Mouse:{}+WheelDown", btn.as_str()),
            Self::SpaceLeftDrag => "Mouse:Space+DragLeft".to_string(),
        }
    }

    #[must_use]
    pub fn parse_token(token: &str) -> Option<Self> {
        let rest = token.strip_prefix("Mouse:")?;
        match rest {
            "WheelUp" => return Some(Self::WheelUp),
            "WheelDown" => return Some(Self::WheelDown),
            "WheelLeft" => return Some(Self::WheelLeft),
            "WheelRight" => return Some(Self::WheelRight),
            "Space+DragLeft" => return Some(Self::SpaceLeftDrag),
            _ => {}
        }
        if let Some(btn_part) = rest.strip_suffix("+WheelUp") {
            return MouseButton::parse_str(btn_part).map(Self::ChordWheelUp);
        }
        if let Some(btn_part) = rest.strip_suffix("+WheelDown") {
            return MouseButton::parse_str(btn_part).map(Self::ChordWheelDown);
        }
        if let Some(btn_part) = rest.strip_prefix("Double") {
            return MouseButton::parse_str(btn_part).map(Self::DoubleClick);
        }
        if let Some(btn_part) = rest.strip_prefix("Drag") {
            return MouseButton::parse_str(btn_part).map(Self::Drag);
        }
        MouseButton::parse_str(rest).map(Self::Click)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputTrigger {
    Key(PhysicalKey),
    Mouse(MouseInput),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Binding {
    pub modifiers: Modifiers,
    pub trigger: InputTrigger,
}

impl Binding {
    #[must_use]
    pub const fn key(key: PhysicalKey) -> Self {
        Self {
            modifiers: Modifiers::NONE,
            trigger: InputTrigger::Key(key),
        }
    }

    #[must_use]
    pub const fn key_with(modifiers: Modifiers, key: PhysicalKey) -> Self {
        Self {
            modifiers,
            trigger: InputTrigger::Key(key),
        }
    }

    #[must_use]
    pub const fn mouse(input: MouseInput) -> Self {
        Self {
            modifiers: Modifiers::NONE,
            trigger: InputTrigger::Mouse(input),
        }
    }

    #[must_use]
    pub const fn mouse_with(modifiers: Modifiers, input: MouseInput) -> Self {
        Self {
            modifiers,
            trigger: InputTrigger::Mouse(input),
        }
    }

    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        let mut modifiers = Modifiers::NONE;
        let mut rest = raw.trim();

        loop {
            if let Some(next) = rest.strip_prefix("Ctrl+") {
                modifiers.ctrl = true;
                rest = next;
            } else if let Some(next) = rest.strip_prefix("Shift+") {
                modifiers.shift = true;
                rest = next;
            } else if let Some(next) = rest.strip_prefix("Alt+") {
                modifiers.alt = true;
                rest = next;
            } else {
                break;
            }
        }

        let trigger = if rest.starts_with("Mouse:") {
            InputTrigger::Mouse(MouseInput::parse_token(rest)?)
        } else {
            InputTrigger::Key(PhysicalKey::parse_str(rest)?)
        };

        Some(Self { modifiers, trigger })
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.modifiers.ctrl {
            formatter.write_str("Ctrl+")?;
        }
        if self.modifiers.shift {
            formatter.write_str("Shift+")?;
        }
        if self.modifiers.alt {
            formatter.write_str("Alt+")?;
        }
        match self.trigger {
            InputTrigger::Key(key) => formatter.write_str(key.as_str()),
            InputTrigger::Mouse(mouse) => formatter.write_str(&mouse.format_token()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapConflict {
    pub scope: BindingScope,
    pub binding: Binding,
    pub actions: Vec<ActionId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    preset: KeymapPreset,
    ordinary: BTreeMap<ActionId, Vec<Binding>>,
    contextual: BTreeMap<(InputMode, ActionId), Vec<Binding>>,
}

fn push_unique_capped(list: &mut Vec<Binding>, binding: Binding) {
    if !list.contains(&binding) && list.len() < MAX_BINDINGS_PER_ACTION {
        list.push(binding);
    }
}

fn edit_ordinary_entries() -> Vec<(ActionId, Vec<Binding>)> {
    vec![
        (
            ActionId::Undo,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyZ)],
        ),
        (
            ActionId::Redo,
            vec![
                Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyY),
                Binding::key_with(Modifiers::CTRL_SHIFT, PhysicalKey::KeyZ),
            ],
        ),
        (
            ActionId::Save,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyS)],
        ),
        (
            ActionId::SaveAs,
            vec![Binding::key_with(Modifiers::CTRL_SHIFT, PhysicalKey::KeyS)],
        ),
        (ActionId::RotateLeft, vec![Binding::key(PhysicalKey::KeyL)]),
        (ActionId::RotateRight, vec![Binding::key(PhysicalKey::KeyR)]),
        (
            ActionId::FlipHorizontal,
            vec![Binding::key(PhysicalKey::KeyH)],
        ),
        (
            ActionId::FlipVertical,
            vec![Binding::key(PhysicalKey::KeyV)],
        ),
        (
            ActionId::OpenCropHorizon,
            vec![Binding::key(PhysicalKey::KeyC)],
        ),
        (
            ActionId::ToggleAnnotate,
            vec![Binding::key(PhysicalKey::KeyP)],
        ),
        (
            ActionId::OpenCompressResize,
            vec![Binding::key(PhysicalKey::KeyE)],
        ),
        (
            ActionId::Print,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyP)],
        ),
        (
            ActionId::ToggleBatchMode,
            vec![Binding::key(PhysicalKey::KeyG)],
        ),
        (
            ActionId::PdfSearch,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyF)],
        ),
    ]
}

fn kadrj_ordinary_entries() -> Vec<(ActionId, Vec<Binding>)> {
    let mut rows = vec![
        (
            ActionId::NextItem,
            vec![
                Binding::key(PhysicalKey::ArrowRight),
                Binding::mouse(MouseInput::Click(MouseButton::Forward)),
            ],
        ),
        (
            ActionId::PrevItem,
            vec![
                Binding::key(PhysicalKey::ArrowLeft),
                Binding::mouse(MouseInput::Click(MouseButton::Back)),
            ],
        ),
        (
            ActionId::NextFile,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::ArrowRight)],
        ),
        (
            ActionId::PrevFile,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::ArrowLeft)],
        ),
        (ActionId::FirstItem, vec![Binding::key(PhysicalKey::Home)]),
        (ActionId::LastItem, vec![Binding::key(PhysicalKey::End)]),
        (
            ActionId::ZoomIn,
            vec![
                Binding::key(PhysicalKey::Equal),
                Binding::key(PhysicalKey::NumpadAdd),
            ],
        ),
        (
            ActionId::ZoomOut,
            vec![
                Binding::key(PhysicalKey::Minus),
                Binding::key(PhysicalKey::NumpadSubtract),
            ],
        ),
        (
            ActionId::ZoomResetFit,
            vec![
                Binding::key(PhysicalKey::Digit0),
                Binding::mouse(MouseInput::Click(MouseButton::Middle)),
            ],
        ),
        (
            ActionId::ZoomActual100,
            vec![Binding::key(PhysicalKey::Digit1)],
        ),
        (
            ActionId::PanDrag,
            vec![Binding::mouse(MouseInput::Drag(MouseButton::Left))],
        ),
        (
            ActionId::ContextMenu,
            vec![Binding::mouse(MouseInput::Click(MouseButton::Right))],
        ),
        (
            ActionId::CycleBackdrop,
            vec![Binding::key(PhysicalKey::KeyB)],
        ),
        (
            ActionId::ToggleFilmstrip,
            vec![
                Binding::key(PhysicalKey::KeyT),
                Binding::key(PhysicalKey::F9),
            ],
        ),
        (
            ActionId::ToggleProperties,
            vec![
                Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyI),
                Binding::key(PhysicalKey::KeyI),
            ],
        ),
        (
            ActionId::ToggleFullscreen,
            vec![
                Binding::key(PhysicalKey::F11),
                Binding::key_with(Modifiers::ALT, PhysicalKey::Enter),
            ],
        ),
        (
            ActionId::ToggleAnimationPause,
            vec![Binding::key(PhysicalKey::Space)],
        ),
        (
            ActionId::OpenFile,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyO)],
        ),
        (
            ActionId::CopyImage,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyC)],
        ),
        (
            ActionId::PasteImage,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyV)],
        ),
        (
            ActionId::DeleteToTrash,
            vec![Binding::key(PhysicalKey::Delete)],
        ),
        (
            ActionId::OpenSettings,
            vec![Binding::key_with(Modifiers::CTRL, PhysicalKey::Comma)],
        ),
        (
            ActionId::EscapeOrExit,
            vec![Binding::key(PhysicalKey::Escape)],
        ),
    ];
    rows.extend(edit_ordinary_entries());
    rows
}

fn apply_picview_overrides(rows: &mut Vec<(ActionId, Vec<Binding>)>) {
    for (action, bindings) in rows.iter_mut() {
        match action {
            ActionId::NextItem => {
                *bindings = vec![
                    Binding::key(PhysicalKey::KeyD),
                    Binding::key(PhysicalKey::ArrowRight),
                ];
            }
            ActionId::PrevItem => {
                *bindings = vec![
                    Binding::key(PhysicalKey::KeyA),
                    Binding::key(PhysicalKey::ArrowLeft),
                ];
            }
            ActionId::ToggleFullscreen => {
                *bindings = vec![
                    Binding::key(PhysicalKey::F11),
                    Binding::mouse(MouseInput::DoubleClick(MouseButton::Left)),
                ];
            }
            _ => {}
        }
    }
    rows.push((
        ActionId::ToggleAlwaysOnTop,
        vec![Binding::key_with(Modifiers::ALT, PhysicalKey::KeyT)],
    ));
}

fn base_ordinary_entries(preset: KeymapPreset) -> Vec<(ActionId, Vec<Binding>)> {
    let mut rows = kadrj_ordinary_entries();
    if preset == KeymapPreset::PicView {
        apply_picview_overrides(&mut rows);
    }
    rows
}

fn assign_wheel_action(
    map: &mut BTreeMap<(InputMode, ActionId), Vec<Binding>>,
    mode: InputMode,
    modifiers: Modifiers,
    action: WheelAction,
) {
    let (up_action, down_action) = match action {
        WheelAction::Zoom => (ActionId::ZoomIn, ActionId::ZoomOut),
        WheelAction::Navigate => (ActionId::PrevItem, ActionId::NextItem),
        WheelAction::Scroll => (ActionId::ScrollUp, ActionId::ScrollDown),
    };
    push_unique_capped(
        map.entry((mode, up_action)).or_default(),
        Binding::mouse_with(modifiers, MouseInput::WheelUp),
    );
    push_unique_capped(
        map.entry((mode, down_action)).or_default(),
        Binding::mouse_with(modifiers, MouseInput::WheelDown),
    );
}

fn add_edit_mode_bindings(
    ctx: &mut BTreeMap<(InputMode, ActionId), Vec<Binding>>,
    edit_mode: InputMode,
) {
    ctx.insert(
        (edit_mode, ActionId::ZoomIn),
        vec![
            Binding::mouse(MouseInput::WheelUp),
            Binding::mouse_with(Modifiers::CTRL, MouseInput::WheelUp),
        ],
    );
    ctx.insert(
        (edit_mode, ActionId::ZoomOut),
        vec![
            Binding::mouse(MouseInput::WheelDown),
            Binding::mouse_with(Modifiers::CTRL, MouseInput::WheelDown),
        ],
    );
}

fn build_contextual_defaults(
    viewer_cfg: &ViewerConfig,
) -> BTreeMap<(InputMode, ActionId), Vec<Binding>> {
    let mut ctx: BTreeMap<(InputMode, ActionId), Vec<Binding>> = BTreeMap::new();

    assign_wheel_action(
        &mut ctx,
        InputMode::Viewer,
        Modifiers::NONE,
        viewer_cfg.wheel_image,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::Viewer,
        Modifiers::CTRL,
        viewer_cfg.ctrl_wheel_image,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::Fullscreen,
        Modifiers::NONE,
        viewer_cfg.wheel_image,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::Fullscreen,
        Modifiers::CTRL,
        viewer_cfg.ctrl_wheel_image,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::Pdf,
        Modifiers::NONE,
        viewer_cfg.wheel_pdf,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::Pdf,
        Modifiers::CTRL,
        viewer_cfg.ctrl_wheel_pdf,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::PdfTextSelect,
        Modifiers::NONE,
        viewer_cfg.wheel_pdf,
    );
    assign_wheel_action(
        &mut ctx,
        InputMode::PdfTextSelect,
        Modifiers::CTRL,
        viewer_cfg.ctrl_wheel_pdf,
    );

    ctx.insert(
        (InputMode::Fullscreen, ActionId::ToggleSlideshow),
        vec![Binding::key(PhysicalKey::Space)],
    );

    for tool_mode in [
        InputMode::Crop,
        InputMode::Horizon,
        InputMode::PdfTextSelect,
        InputMode::Annotate,
    ] {
        ctx.insert(
            (tool_mode, ActionId::PanDrag),
            vec![Binding::mouse(MouseInput::SpaceLeftDrag)],
        );
        ctx.insert(
            (tool_mode, ActionId::EscapeOrExit),
            vec![Binding::key(PhysicalKey::Escape)],
        );
    }

    for edit_mode in [InputMode::Crop, InputMode::Horizon, InputMode::Annotate] {
        add_edit_mode_bindings(&mut ctx, edit_mode);
    }

    ctx
}

fn parse_override_key(raw_key: &str) -> Option<(BindingScope, ActionId)> {
    if let Some((mode_str, action_str)) = raw_key.split_once(':') {
        let mode = InputMode::parse_str(mode_str)?;
        let action = ActionId::parse_str(action_str)?;
        Some((BindingScope::Contextual(mode), action))
    } else {
        let action = ActionId::parse_str(raw_key)?;
        Some((BindingScope::Ordinary, action))
    }
}

fn format_override_key(scope: BindingScope, action: ActionId) -> String {
    match scope {
        BindingScope::Ordinary => action.as_str().to_string(),
        BindingScope::Contextual(mode) => format!("{}:{}", mode.as_str(), action.as_str()),
    }
}

fn collect_scope_conflicts(
    scope: BindingScope,
    entries: impl Iterator<Item = (ActionId, Vec<Binding>)>,
    out: &mut Vec<KeymapConflict>,
) {
    let mut by_binding: BTreeMap<Binding, Vec<ActionId>> = BTreeMap::new();
    for (action, bindings) in entries {
        for binding in bindings {
            let list = by_binding.entry(binding).or_default();
            if !list.contains(&action) {
                list.push(action);
            }
        }
    }
    for (binding, actions) in by_binding {
        if actions.len() > 1 {
            out.push(KeymapConflict {
                scope,
                binding,
                actions,
            });
        }
    }
}

impl Keymap {
    #[must_use]
    pub fn from_preset(preset: KeymapPreset, viewer_cfg: &ViewerConfig) -> Self {
        let mut ordinary = BTreeMap::new();
        for (action, bindings) in base_ordinary_entries(preset) {
            ordinary.insert(action, bindings);
        }
        let contextual = build_contextual_defaults(viewer_cfg);
        Self {
            preset,
            ordinary,
            contextual,
        }
    }

    #[must_use]
    pub fn from_config(keymap_cfg: &KeymapConfig, viewer_cfg: &ViewerConfig) -> Self {
        let mut keymap = Self::from_preset(keymap_cfg.preset, viewer_cfg);
        for (raw_key, raw_bindings) in &keymap_cfg.overrides {
            let Some((scope, action)) = parse_override_key(raw_key) else {
                continue;
            };
            let mut parsed = Vec::with_capacity(MAX_BINDINGS_PER_ACTION);
            for token in raw_bindings {
                if let Some(binding) = Binding::parse_str(token) {
                    push_unique_capped(&mut parsed, binding);
                }
            }
            keymap.set_bindings(scope, action, parsed);
        }
        keymap
    }

    #[must_use]
    pub const fn preset(&self) -> KeymapPreset {
        self.preset
    }

    #[must_use]
    pub fn bindings(&self, scope: BindingScope, action: ActionId) -> &[Binding] {
        match scope {
            BindingScope::Ordinary => self.ordinary.get(&action).map_or(&[], Vec::as_slice),
            BindingScope::Contextual(mode) => self
                .contextual
                .get(&(mode, action))
                .map_or(&[], Vec::as_slice),
        }
    }

    pub fn set_bindings(&mut self, scope: BindingScope, action: ActionId, bindings: Vec<Binding>) {
        let mut deduped = Vec::with_capacity(MAX_BINDINGS_PER_ACTION);
        for binding in bindings {
            push_unique_capped(&mut deduped, binding);
        }
        match scope {
            BindingScope::Ordinary => {
                self.ordinary.insert(action, deduped);
            }
            BindingScope::Contextual(mode) => {
                self.contextual.insert((mode, action), deduped);
            }
        }
    }

    pub fn reset_action(
        &mut self,
        scope: BindingScope,
        action: ActionId,
        viewer_cfg: &ViewerConfig,
    ) {
        let defaults = Self::from_preset(self.preset, viewer_cfg);
        let default_bindings = defaults.bindings(scope, action).to_vec();
        self.set_bindings(scope, action, default_bindings);
    }

    const fn is_edit_safe_action(action: ActionId) -> bool {
        matches!(
            action,
            ActionId::ZoomIn
                | ActionId::ZoomOut
                | ActionId::ZoomResetFit
                | ActionId::ZoomActual100
                | ActionId::ZoomFitWidth
                | ActionId::CycleBackdrop
                | ActionId::ToggleFullscreen
                | ActionId::CopyImage
                | ActionId::OpenSettings
                | ActionId::Undo
                | ActionId::Redo
                | ActionId::Save
                | ActionId::SaveAs
        )
    }

    const fn is_pdf_text_safe_action(action: ActionId) -> bool {
        matches!(
            action,
            ActionId::NextItem
                | ActionId::PrevItem
                | ActionId::NextFile
                | ActionId::PrevFile
                | ActionId::FirstItem
                | ActionId::LastItem
                | ActionId::ZoomIn
                | ActionId::ZoomOut
                | ActionId::ZoomResetFit
                | ActionId::ZoomActual100
                | ActionId::ZoomFitWidth
                | ActionId::ScrollUp
                | ActionId::ScrollDown
                | ActionId::ScrollLeft
                | ActionId::ScrollRight
                | ActionId::ContextMenu
                | ActionId::ToggleFilmstrip
                | ActionId::ToggleProperties
                | ActionId::ToggleFullscreen
                | ActionId::ToggleAlwaysOnTop
                | ActionId::CopyImage
                | ActionId::PdfSearch
                | ActionId::OpenSettings
                | ActionId::Undo
        )
    }

    const fn is_annotate_safe_action(action: ActionId) -> bool {
        matches!(
            action,
            ActionId::NextItem
                | ActionId::PrevItem
                | ActionId::NextFile
                | ActionId::PrevFile
                | ActionId::FirstItem
                | ActionId::LastItem
                | ActionId::ZoomIn
                | ActionId::ZoomOut
                | ActionId::ZoomResetFit
                | ActionId::ZoomActual100
                | ActionId::ZoomFitWidth
                | ActionId::ScrollUp
                | ActionId::ScrollDown
                | ActionId::ScrollLeft
                | ActionId::ScrollRight
                | ActionId::CycleBackdrop
                | ActionId::ToggleFilmstrip
                | ActionId::ToggleProperties
                | ActionId::ToggleFullscreen
                | ActionId::ToggleAlwaysOnTop
                | ActionId::CopyImage
                | ActionId::Undo
                | ActionId::Redo
                | ActionId::Save
                | ActionId::SaveAs
                | ActionId::ToggleAnnotate
                | ActionId::OpenSettings
        )
    }

    #[must_use]
    pub fn resolve(&self, mode: InputMode, binding: Binding) -> Option<ActionId> {
        if let Some((&(_, action), _)) = self
            .contextual
            .iter()
            .find(|((ctx_mode, _), list)| *ctx_mode == mode && list.contains(&binding))
        {
            return Some(action);
        }

        if mode.is_exclusive_tool() {
            if matches!(mode, InputMode::Crop | InputMode::Horizon)
                && matches!(
                    binding.trigger,
                    InputTrigger::Key(_)
                        | InputTrigger::Mouse(MouseInput::Click(MouseButton::Middle))
                )
            {
                return self.ordinary.iter().find_map(|(&action, list)| {
                    (Self::is_edit_safe_action(action) && list.contains(&binding)).then_some(action)
                });
            }
            if mode == InputMode::PdfTextSelect
                && matches!(
                    binding.trigger,
                    InputTrigger::Key(_)
                        | InputTrigger::Mouse(MouseInput::Click(
                            MouseButton::Middle
                                | MouseButton::Right
                                | MouseButton::Back
                                | MouseButton::Forward
                        ))
                )
            {
                return self.ordinary.iter().find_map(|(&action, list)| {
                    (Self::is_pdf_text_safe_action(action) && list.contains(&binding))
                        .then_some(action)
                });
            }
            if mode == InputMode::Annotate
                && matches!(
                    binding.trigger,
                    InputTrigger::Key(_)
                        | InputTrigger::Mouse(MouseInput::Click(
                            MouseButton::Middle | MouseButton::Back | MouseButton::Forward
                        ))
                )
            {
                return self.ordinary.iter().find_map(|(&action, list)| {
                    (Self::is_annotate_safe_action(action) && list.contains(&binding))
                        .then_some(action)
                });
            }
            return None;
        }

        self.ordinary
            .iter()
            .find_map(|(&action, list)| list.contains(&binding).then_some(action))
    }

    #[must_use]
    pub fn detect_conflicts(&self) -> Vec<KeymapConflict> {
        let mut conflicts = Vec::new();
        collect_scope_conflicts(
            BindingScope::Ordinary,
            self.ordinary.iter().map(|(&a, list)| (a, list.clone())),
            &mut conflicts,
        );

        let all_modes = [
            InputMode::Viewer,
            InputMode::Pdf,
            InputMode::Fullscreen,
            InputMode::Crop,
            InputMode::Horizon,
            InputMode::PdfTextSelect,
            InputMode::Annotate,
        ];
        for mode in all_modes {
            let entries = self
                .contextual
                .iter()
                .filter(|((m, _), _)| *m == mode)
                .map(|(&(_, action), list)| (action, list.clone()));
            collect_scope_conflicts(BindingScope::Contextual(mode), entries, &mut conflicts);
        }

        conflicts
    }

    #[must_use]
    pub fn to_config(&self, viewer_cfg: &ViewerConfig) -> KeymapConfig {
        let baseline = Self::from_preset(self.preset, viewer_cfg);
        let mut overrides = BTreeMap::new();

        for action in ActionId::all() {
            let current = self.bindings(BindingScope::Ordinary, action);
            let default = baseline.bindings(BindingScope::Ordinary, action);
            if current != default {
                overrides.insert(
                    format_override_key(BindingScope::Ordinary, action),
                    current.iter().map(ToString::to_string).collect(),
                );
            }
        }

        for &(mode, action) in self.contextual.keys().chain(baseline.contextual.keys()) {
            let scope = BindingScope::Contextual(mode);
            let key = format_override_key(scope, action);
            if overrides.contains_key(&key) {
                continue;
            }
            let current = self.bindings(scope, action);
            let default = baseline.bindings(scope, action);
            if current != default {
                overrides.insert(key, current.iter().map(ToString::to_string).collect());
            }
        }

        KeymapConfig {
            preset: self.preset,
            overrides,
            other: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use kadrj_platform::{KeymapConfig, KeymapPreset, ViewerConfig, WheelAction};

    use super::{
        ActionId, Binding, BindingScope, InputMode, Keymap, Modifiers, MouseButton, MouseInput,
        PhysicalKey,
    };

    #[test]
    fn resolves_viewer_and_pdf_wheel_actions_independently() {
        let viewer_cfg = ViewerConfig::default();
        let keymap = Keymap::from_preset(KeymapPreset::Kadrj, &viewer_cfg);

        let wheel_up = Binding::mouse(MouseInput::WheelUp);
        let ctrl_wheel_up = Binding::mouse_with(Modifiers::CTRL, MouseInput::WheelUp);

        assert_eq!(
            keymap.resolve(InputMode::Viewer, wheel_up),
            Some(ActionId::ZoomIn)
        );
        assert_eq!(
            keymap.resolve(InputMode::Pdf, wheel_up),
            Some(ActionId::PrevItem)
        );
        assert_eq!(
            keymap.resolve(InputMode::Pdf, ctrl_wheel_up),
            Some(ActionId::ZoomIn)
        );
    }

    #[test]
    fn exclusive_tool_modes_block_ordinary_mouse_and_allow_space_pan() {
        let keymap = Keymap::from_preset(KeymapPreset::Kadrj, &ViewerConfig::default());

        assert_eq!(
            keymap.resolve(
                InputMode::Crop,
                Binding::mouse(MouseInput::Click(MouseButton::Right))
            ),
            None
        );
        assert_eq!(
            keymap.resolve(InputMode::Crop, Binding::mouse(MouseInput::SpaceLeftDrag)),
            Some(ActionId::PanDrag)
        );
        assert_eq!(
            keymap.resolve(InputMode::Crop, Binding::key(PhysicalKey::Escape)),
            Some(ActionId::EscapeOrExit)
        );
    }

    #[test]
    fn resolves_edit_shortcuts_and_zoom_in_crop_mode() {
        let keymap = Keymap::from_preset(KeymapPreset::Kadrj, &ViewerConfig::default());
        assert_eq!(
            keymap.resolve(
                InputMode::Viewer,
                Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyZ)
            ),
            Some(ActionId::Undo)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::Viewer,
                Binding::key_with(Modifiers::CTRL_SHIFT, PhysicalKey::KeyS)
            ),
            Some(ActionId::SaveAs)
        );
        assert_eq!(
            keymap.resolve(InputMode::Crop, Binding::mouse(MouseInput::WheelUp)),
            Some(ActionId::ZoomIn)
        );
        for mode in [InputMode::Crop, InputMode::Horizon] {
            assert_eq!(
                keymap.resolve(mode, Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyS)),
                Some(ActionId::Save)
            );
            assert_eq!(
                keymap.resolve(
                    mode,
                    Binding::key_with(Modifiers::CTRL_SHIFT, PhysicalKey::KeyS)
                ),
                Some(ActionId::SaveAs)
            );
            assert_eq!(
                keymap.resolve(mode, Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyC)),
                Some(ActionId::CopyImage)
            );
            assert_eq!(
                keymap.resolve(mode, Binding::key(PhysicalKey::NumpadAdd)),
                Some(ActionId::ZoomIn)
            );
            assert_eq!(
                keymap.resolve(mode, Binding::key(PhysicalKey::NumpadSubtract)),
                Some(ActionId::ZoomOut)
            );
            assert_eq!(
                keymap.resolve(mode, Binding::key(PhysicalKey::ArrowRight)),
                None
            );
        }
    }

    #[test]
    fn binding_roundtrips_chords_modifiers_and_scan_codes() {
        let samples = [
            Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyS),
            Binding::mouse(MouseInput::ChordWheelUp(MouseButton::Right)),
            Binding::mouse_with(Modifiers::ALT, MouseInput::DoubleClick(MouseButton::Left)),
            Binding::mouse(MouseInput::SpaceLeftDrag),
        ];

        for binding in samples {
            let text = binding.to_string();
            assert_eq!(Binding::parse_str(&text), Some(binding));
        }
    }

    #[test]
    fn overrides_roundtrip_and_conflict_detector_catches_duplicates() {
        let viewer_cfg = ViewerConfig {
            wheel_image: WheelAction::Zoom,
            ..ViewerConfig::default()
        };
        let mut keymap = Keymap::from_preset(KeymapPreset::Kadrj, &viewer_cfg);
        assert_eq!(
            keymap.detect_conflicts(),
            Vec::<super::KeymapConflict>::new()
        );

        let chord = Binding::mouse(MouseInput::ChordWheelUp(MouseButton::Right));
        keymap.set_bindings(
            BindingScope::Ordinary,
            ActionId::ZoomIn,
            vec![chord, Binding::key(PhysicalKey::ArrowRight)],
        );
        let conflicts = keymap.detect_conflicts();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].binding, Binding::key(PhysicalKey::ArrowRight));

        let exported: KeymapConfig = keymap.to_config(&viewer_cfg);
        assert_eq!(exported.overrides.len(), 1);
        assert!(exported.overrides.contains_key("zoom_in"));

        let restored = Keymap::from_config(&exported, &viewer_cfg);
        assert_eq!(
            restored.bindings(BindingScope::Ordinary, ActionId::ZoomIn),
            &[chord, Binding::key(PhysicalKey::ArrowRight)]
        );
    }

    #[test]
    fn tool_print_and_batch_shortcuts_are_conflict_free_in_all_presets() {
        let viewer_cfg = ViewerConfig::default();
        for preset in [KeymapPreset::Kadrj, KeymapPreset::PicView] {
            let keymap = Keymap::from_preset(preset, &viewer_cfg);
            assert_eq!(
                keymap.detect_conflicts(),
                Vec::<super::KeymapConflict>::new()
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyL)),
                Some(ActionId::RotateLeft)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyR)),
                Some(ActionId::RotateRight)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyH)),
                Some(ActionId::FlipHorizontal)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyV)),
                Some(ActionId::FlipVertical)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyC)),
                Some(ActionId::OpenCropHorizon)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyP)),
                Some(ActionId::ToggleAnnotate)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyE)),
                Some(ActionId::OpenCompressResize)
            );
            assert_eq!(
                keymap.resolve(
                    InputMode::Viewer,
                    Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyP)
                ),
                Some(ActionId::Print)
            );
            assert_eq!(
                keymap.resolve(InputMode::Viewer, Binding::key(PhysicalKey::KeyG)),
                Some(ActionId::ToggleBatchMode)
            );
            assert_eq!(
                keymap.resolve(
                    InputMode::Pdf,
                    Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyF)
                ),
                Some(ActionId::PdfSearch)
            );
        }
    }

    #[test]
    fn pdf_text_select_allows_copy_search_context_and_blocks_left_drag() {
        let keymap = Keymap::from_preset(KeymapPreset::Kadrj, &ViewerConfig::default());
        assert_eq!(
            keymap.resolve(
                InputMode::PdfTextSelect,
                Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyC)
            ),
            Some(ActionId::CopyImage)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::PdfTextSelect,
                Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyF)
            ),
            Some(ActionId::PdfSearch)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::PdfTextSelect,
                Binding::mouse(MouseInput::Click(MouseButton::Right))
            ),
            Some(ActionId::ContextMenu)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::PdfTextSelect,
                Binding::mouse(MouseInput::Drag(MouseButton::Left))
            ),
            None
        );
        assert_eq!(
            keymap.resolve(
                InputMode::PdfTextSelect,
                Binding::mouse(MouseInput::SpaceLeftDrag)
            ),
            Some(ActionId::PanDrag)
        );
    }

    #[test]
    fn annotate_mode_allows_shortcuts_zoom_navigation_and_blocks_left_drag() {
        let keymap = Keymap::from_preset(KeymapPreset::Kadrj, &ViewerConfig::default());
        assert_eq!(
            keymap.resolve(InputMode::Annotate, Binding::key(PhysicalKey::KeyP)),
            Some(ActionId::ToggleAnnotate)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::Annotate,
                Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyZ)
            ),
            Some(ActionId::Undo)
        );
        assert_eq!(
            keymap.resolve(InputMode::Annotate, Binding::key(PhysicalKey::ArrowRight)),
            Some(ActionId::NextItem)
        );
        assert_eq!(
            keymap.resolve(InputMode::Annotate, Binding::mouse(MouseInput::WheelUp)),
            Some(ActionId::ZoomIn)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::Annotate,
                Binding::mouse_with(Modifiers::CTRL, MouseInput::WheelDown)
            ),
            Some(ActionId::ZoomOut)
        );
        assert_eq!(
            keymap.resolve(
                InputMode::Annotate,
                Binding::mouse(MouseInput::Drag(MouseButton::Left))
            ),
            None
        );
        assert_eq!(
            keymap.resolve(
                InputMode::Annotate,
                Binding::mouse(MouseInput::Click(MouseButton::Right))
            ),
            None
        );
        assert_eq!(
            keymap.resolve(
                InputMode::Annotate,
                Binding::mouse(MouseInput::SpaceLeftDrag)
            ),
            Some(ActionId::PanDrag)
        );
    }
}
