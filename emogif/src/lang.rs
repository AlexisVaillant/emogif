//! Interface language: English or French.
//!
//! Set by `language` in emogif.toml ("auto" by default: the Windows display
//! language). Texts are written where they are used, as English / French
//! pairs: `tr("Quit", "Quitter")`.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Globalization::GetUserDefaultUILanguage;

static FRENCH: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// French if Windows is in French, English otherwise.
    #[default]
    Auto,
    En,
    Fr,
}

impl Language {
    /// Its value in emogif.toml.
    pub fn as_str(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            Language::En => "en",
            Language::Fr => "fr",
        }
    }

    pub fn is_french(self) -> bool {
        match self {
            Language::Auto => system_is_french(),
            Language::En => false,
            Language::Fr => true,
        }
    }
}

/// Windows display language (primary language identifier 0x0C = French).
pub fn system_is_french() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x0C }
}

pub fn set(language: Language) {
    FRENCH.store(language.is_french(), Ordering::Relaxed);
}

pub fn is_french() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

/// The text in the current language.
pub fn tr<T>(en: T, fr: T) -> T {
    if is_french() { fr } else { en }
}
