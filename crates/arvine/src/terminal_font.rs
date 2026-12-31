//! The terminal's font and text size, saved in `terminal.json` beside `ui.json`.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalFont {
    #[default]
    Consolas,
    CascadiaMono,
    JetBrainsMono,
    FiraCode,
}

impl TerminalFont {
    pub const ALL: [Self; 4] = [
        Self::Consolas,
        Self::CascadiaMono,
        Self::JetBrainsMono,
        Self::FiraCode,
    ];

    /// The Windows family name, also used as the label.
    pub fn family(self) -> &'static str {
        match self {
            Self::Consolas => "Consolas",
            Self::CascadiaMono => "Cascadia Mono",
            Self::JetBrainsMono => "JetBrains Mono",
            Self::FiraCode => "Fira Code",
        }
    }

    fn is_in(self, installed: &[String]) -> bool {
        installed
            .iter()
            .any(|name| name.eq_ignore_ascii_case(self.family()))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalSize {
    Small,
    #[default]
    Normal,
    Large,
    Larger,
}

impl TerminalSize {
    pub const ALL: [Self; 4] = [Self::Small, Self::Normal, Self::Large, Self::Larger];

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Normal => "Normal",
            Self::Large => "Large",
            Self::Larger => "Larger",
        }
    }

    pub fn px(self) -> f32 {
        match self {
            Self::Small => 11.0,
            Self::Normal => 12.0,
            Self::Large => 14.0,
            Self::Larger => 17.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalLook {
    pub font: TerminalFont,
    pub size: TerminalSize,
}

impl TerminalLook {
    pub fn load(home: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(home.join("terminal.json")) else {
            return Self::default();
        };
        let Ok(file) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw)
        else {
            return Self::default();
        };
        // Apply one field at a time so an invalid value costs only that field.
        file.into_iter()
            .fold(Self::default(), |look, (key, value)| {
                let mut next = serde_json::json!(look);
                next[key] = value;
                serde_json::from_value(next).unwrap_or(look)
            })
    }

    pub fn save(self, home: &Path) -> Result<(), String> {
        std::fs::create_dir_all(home)
            .map_err(|e| format!("create terminal look dir {}: {e}", home.display()))?;
        let json = serde_json::to_string_pretty(&self)
            .map_err(|e| format!("serialize terminal look: {e}"))?;
        std::fs::write(home.join("terminal.json"), json)
            .map_err(|e| format!("write terminal.json: {e}"))
    }

    /// The chosen family when it is installed, else Consolas.
    pub fn family(self, installed: &[String]) -> &'static str {
        if self.font.is_in(installed) {
            self.font.family()
        } else {
            TerminalFont::Consolas.family()
        }
    }
}

/// The fonts to offer: Consolas always, then the other installed ones.
pub fn choices(installed: &[String]) -> Vec<TerminalFont> {
    TerminalFont::ALL
        .into_iter()
        .filter(|&font| font == TerminalFont::Consolas || font.is_in(installed))
        .collect()
}
