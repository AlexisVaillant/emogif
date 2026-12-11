//! Langue de l'interface : anglais ou français.
//!
//! Réglée par `language` dans emogif.toml ("auto" par défaut : la langue
//! de Windows). Les textes sont écrits sur place, en paires anglais /
//! français : `tr("Quit", "Quitter")`.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Globalization::GetUserDefaultUILanguage;

static FRENCH: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Français si Windows est en français, anglais sinon.
    #[default]
    Auto,
    En,
    Fr,
}

impl Language {
    pub fn is_french(self) -> bool {
        match self {
            Language::Auto => system_is_french(),
            Language::En => false,
            Language::Fr => true,
        }
    }
}

/// Langue d'affichage de Windows (identifiant de langue primaire 0x0C).
pub fn system_is_french() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3FF == 0x0C }
}

pub fn set(language: Language) {
    FRENCH.store(language.is_french(), Ordering::Relaxed);
}

pub fn is_french() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

/// Le texte dans la langue courante.
pub fn tr<T>(en: T, fr: T) -> T {
    if is_french() { fr } else { en }
}
