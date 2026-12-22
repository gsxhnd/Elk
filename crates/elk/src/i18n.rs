//! Interface language.
//!
//! Every label of the shell picks its text with [`Lang::pick`], so switching
//! the language in the settings window changes the whole interface at once.
//! Sample data — repository names, commit messages, diffs — is not translated.

use std::fmt::Display;

/// The language the interface is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// Simplified Chinese.
    Zh,
    /// English.
    En,
}

impl Lang {
    /// The language `value` of `config.toml` asks for: `zh-CN`, `en`, or `auto`
    /// for the system's.
    pub fn from_config(value: &str) -> Self {
        match value {
            "en" => Lang::En,
            "zh-CN" | "zh" => Lang::Zh,
            _ => system(),
        }
    }

    /// The text of this language.
    pub fn pick(self, zh: &'static str, en: &'static str) -> &'static str {
        match self {
            Lang::Zh => zh,
            Lang::En => en,
        }
    }

    /// The text of this language, built from parts.
    pub fn text(self, zh: impl Display, en: impl Display) -> String {
        match self {
            Lang::Zh => zh.to_string(),
            Lang::En => en.to_string(),
        }
    }
}

/// The language of the system: Chinese unless it says otherwise.
fn system() -> Lang {
    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    if locale.starts_with("en") {
        Lang::En
    } else {
        Lang::Zh
    }
}
