use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Every global shortcut action in Killa Kiwi — all fully customizable!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HotkeyAction {
    ToggleMute,
    ToggleDeafen,
    SaveClip,
    ToggleStream,
    PushToTalk,
}

impl HotkeyAction {
    pub fn all() -> &'static [HotkeyAction] {
        &[
            HotkeyAction::ToggleMute,
            HotkeyAction::ToggleDeafen,
            HotkeyAction::SaveClip,
            HotkeyAction::ToggleStream,
            HotkeyAction::PushToTalk,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleMute => "Toggle Microphone Mute",
            Self::ToggleDeafen => "Toggle Deafen",
            Self::SaveClip => "Save Replay Clip",
            Self::ToggleStream => "Start / Stop Live Stream",
            Self::PushToTalk => "Push-to-Talk (Hold)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ToggleMute => "Mute or unmute your mic from any game or window",
            Self::ToggleDeafen => "Mute all incoming voice & mic globally",
            Self::SaveClip => "Export the rolling replay buffer (with Desktop/App + Mic audio) to .mkv",
            Self::ToggleStream => "Toggle screen/window streaming globally",
            Self::PushToTalk => "Hold to transmit when Push-to-Talk is enabled in Audio",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl HotkeyBinding {
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: &str) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            key: key.to_string(),
            enabled: true,
        }
    }

    pub fn unbound() -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: false,
            key: String::new(),
            enabled: false,
        }
    }

    pub fn display_label(&self) -> String {
        if !self.enabled || self.key.is_empty() {
            return "Unbound".to_string();
        }
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        parts.push(&self.key);
        parts.join(" + ")
    }

    pub fn to_global_hotkey(&self) -> Option<HotKey> {
        if !self.enabled || self.key.is_empty() {
            return None;
        }
        let code = key_name_to_code(&self.key)?;
        let mut mods = Modifiers::empty();
        if self.ctrl {
            mods |= Modifiers::CONTROL;
        }
        if self.shift {
            mods |= Modifiers::SHIFT;
        }
        if self.alt {
            mods |= Modifiers::ALT;
        }
        let mods_opt = if mods.is_empty() { None } else { Some(mods) };
        Some(HotKey::new(mods_opt, code))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyConfig {
    #[serde(default = "default_mute_hk")]
    pub toggle_mute: HotkeyBinding,
    #[serde(default = "default_deaf_hk")]
    pub toggle_deafen: HotkeyBinding,
    #[serde(default = "default_clip_hk")]
    pub save_clip: HotkeyBinding,
    #[serde(default = "default_stream_hk")]
    pub toggle_stream: HotkeyBinding,
    #[serde(default = "default_ptt_hk")]
    pub push_to_talk: HotkeyBinding,
}

fn default_mute_hk() -> HotkeyBinding {
    HotkeyBinding::new(true, true, false, "M")
}
fn default_deaf_hk() -> HotkeyBinding {
    HotkeyBinding::new(true, true, false, "D")
}
fn default_clip_hk() -> HotkeyBinding {
    HotkeyBinding::new(true, true, false, "C")
}
fn default_stream_hk() -> HotkeyBinding {
    HotkeyBinding::new(true, true, false, "S")
}
fn default_ptt_hk() -> HotkeyBinding {
    HotkeyBinding::new(false, false, true, "V")
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            toggle_mute: default_mute_hk(),
            toggle_deafen: default_deaf_hk(),
            save_clip: default_clip_hk(),
            toggle_stream: default_stream_hk(),
            push_to_talk: default_ptt_hk(),
        }
    }
}

impl HotkeyConfig {
    pub fn get(&self, action: HotkeyAction) -> &HotkeyBinding {
        match action {
            HotkeyAction::ToggleMute => &self.toggle_mute,
            HotkeyAction::ToggleDeafen => &self.toggle_deafen,
            HotkeyAction::SaveClip => &self.save_clip,
            HotkeyAction::ToggleStream => &self.toggle_stream,
            HotkeyAction::PushToTalk => &self.push_to_talk,
        }
    }

    pub fn set(&mut self, action: HotkeyAction, binding: HotkeyBinding) {
        match action {
            HotkeyAction::ToggleMute => self.toggle_mute = binding,
            HotkeyAction::ToggleDeafen => self.toggle_deafen = binding,
            HotkeyAction::SaveClip => self.save_clip = binding,
            HotkeyAction::ToggleStream => self.toggle_stream = binding,
            HotkeyAction::PushToTalk => self.push_to_talk = binding,
        }
    }
}

/// Manages active OS-level global hotkey registrations and maps event IDs back to `HotkeyAction`.
pub struct HotkeyRegistry {
    mgr: Option<GlobalHotKeyManager>,
    active_hotkeys: Vec<HotKey>,
    id_to_action: HashMap<u32, HotkeyAction>,
}

impl HotkeyRegistry {
    pub fn new(cfg: &HotkeyConfig) -> Self {
        let mut reg = Self {
            mgr: GlobalHotKeyManager::new().ok(),
            active_hotkeys: Vec::new(),
            id_to_action: HashMap::new(),
        };
        reg.apply(cfg);
        reg
    }

    /// Unregister all previous hotkeys and register the updated `HotkeyConfig` live.
    /// Returns any human-readable warnings if the OS rejected a hotkey (e.g. already taken by another app).
    pub fn apply(&mut self, cfg: &HotkeyConfig) -> Vec<String> {
        let mut warnings = Vec::new();
        let Some(mgr) = self.mgr.as_ref() else {
            return warnings;
        };
        for hk in self.active_hotkeys.drain(..) {
            let _ = mgr.unregister(hk);
        }
        self.id_to_action.clear();

        for &action in HotkeyAction::all() {
            let binding = cfg.get(action);
            if let Some(hk) = binding.to_global_hotkey() {
                match mgr.register(hk) {
                    Ok(()) => {
                        self.id_to_action.insert(hk.id(), action);
                        self.active_hotkeys.push(hk);
                    }
                    Err(e) => {
                        warnings.push(format!(
                            "Could not register {} ({}): {e}",
                            action.label(),
                            binding.display_label()
                        ));
                    }
                }
            }
        }
        warnings
    }

    pub fn lookup(&self, id: u32) -> Option<HotkeyAction> {
        self.id_to_action.get(&id).copied()
    }
}

/// Convert an `egui::Key` pressed during live key recording into our canonical key name.
pub fn egui_key_to_name(key: egui::Key) -> Option<&'static str> {
    use egui::Key::*;
    Some(match key {
        A => "A",
        B => "B",
        C => "C",
        D => "D",
        E => "E",
        F => "F",
        G => "G",
        H => "H",
        I => "I",
        J => "J",
        K => "K",
        L => "L",
        M => "M",
        N => "N",
        O => "O",
        P => "P",
        Q => "Q",
        R => "R",
        S => "S",
        T => "T",
        U => "U",
        V => "V",
        W => "W",
        X => "X",
        Y => "Y",
        Z => "Z",
        Num0 => "0",
        Num1 => "1",
        Num2 => "2",
        Num3 => "3",
        Num4 => "4",
        Num5 => "5",
        Num6 => "6",
        Num7 => "7",
        Num8 => "8",
        Num9 => "9",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        Space => "Space",
        Tab => "Tab",
        Insert => "Insert",
        Delete => "Delete",
        Home => "Home",
        End => "End",
        PageUp => "PageUp",
        PageDown => "PageDown",
        Backtick => "Backquote",
        Minus => "Minus",
        Equals => "Equal",
        OpenBracket => "BracketLeft",
        CloseBracket => "BracketRight",
        Backslash => "Backslash",
        Semicolon => "Semicolon",
        Quote => "Quote",
        Comma => "Comma",
        Period => "Period",
        Slash => "Slash",
        ArrowUp => "ArrowUp",
        ArrowDown => "ArrowDown",
        ArrowLeft => "ArrowLeft",
        ArrowRight => "ArrowRight",
        _ => return None,
    })
}

pub fn key_name_to_code(name: &str) -> Option<Code> {
    Some(match name {
        "A" => Code::KeyA,
        "B" => Code::KeyB,
        "C" => Code::KeyC,
        "D" => Code::KeyD,
        "E" => Code::KeyE,
        "F" => Code::KeyF,
        "G" => Code::KeyG,
        "H" => Code::KeyH,
        "I" => Code::KeyI,
        "J" => Code::KeyJ,
        "K" => Code::KeyK,
        "L" => Code::KeyL,
        "M" => Code::KeyM,
        "N" => Code::KeyN,
        "O" => Code::KeyO,
        "P" => Code::KeyP,
        "Q" => Code::KeyQ,
        "R" => Code::KeyR,
        "S" => Code::KeyS,
        "T" => Code::KeyT,
        "U" => Code::KeyU,
        "V" => Code::KeyV,
        "W" => Code::KeyW,
        "X" => Code::KeyX,
        "Y" => Code::KeyY,
        "Z" => Code::KeyZ,
        "0" => Code::Digit0,
        "1" => Code::Digit1,
        "2" => Code::Digit2,
        "3" => Code::Digit3,
        "4" => Code::Digit4,
        "5" => Code::Digit5,
        "6" => Code::Digit6,
        "7" => Code::Digit7,
        "8" => Code::Digit8,
        "9" => Code::Digit9,
        "F1" => Code::F1,
        "F2" => Code::F2,
        "F3" => Code::F3,
        "F4" => Code::F4,
        "F5" => Code::F5,
        "F6" => Code::F6,
        "F7" => Code::F7,
        "F8" => Code::F8,
        "F9" => Code::F9,
        "F10" => Code::F10,
        "F11" => Code::F11,
        "F12" => Code::F12,
        "Space" => Code::Space,
        "Tab" => Code::Tab,
        "Insert" => Code::Insert,
        "Delete" => Code::Delete,
        "Home" => Code::Home,
        "End" => Code::End,
        "PageUp" => Code::PageUp,
        "PageDown" => Code::PageDown,
        "Backquote" => Code::Backquote,
        "Minus" => Code::Minus,
        "Equal" => Code::Equal,
        "BracketLeft" => Code::BracketLeft,
        "BracketRight" => Code::BracketRight,
        "Backslash" => Code::Backslash,
        "Semicolon" => Code::Semicolon,
        "Quote" => Code::Quote,
        "Comma" => Code::Comma,
        "Period" => Code::Period,
        "Slash" => Code::Slash,
        "ArrowUp" => Code::ArrowUp,
        "ArrowDown" => Code::ArrowDown,
        "ArrowLeft" => Code::ArrowLeft,
        "ArrowRight" => Code::ArrowRight,
        _ => return None,
    })
}
