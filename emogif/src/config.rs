//! Configuration : dossier de la bibliothèque et fichier `emogif.toml`.

use std::{fs, io, path::Path, path::PathBuf};

use crate::lang::{self, Language};

/// Bouton latéral « avancer » : rarement utilisé, contrairement à
/// « précédent » (retour du navigateur) et au clic molette.
pub const DEFAULT_TRIGGER: &str = "Mouse5";

const DEFAULT_TOML_EN: &str = r#"# Emogif — settings
#
# Button or shortcut to HOLD to open the wheel, then release to paste.
# A short press keeps the wheel open: then pick with a click.
#
# Examples: "Mouse5" (forward side button), "Mouse4", "MiddleClick",
#           "Ctrl+Shift+G", "Alt+Q", "F13"
trigger = "Mouse5"

# Outside a text field:
#   "copy"        the wheel opens, the GIF is copied (Ctrl+V to paste it)
#   "passthrough" the wheel does not open, the button keeps its normal role
#   "paste"       no detection, always paste
outside_text = "copy"

# Interface language: "auto" (same as Windows), "en" (English), "fr" (French)
language = "auto"
"#;

const DEFAULT_TOML_FR: &str = r#"# Emogif — configuration
#
# Bouton ou raccourci à MAINTENIR pour ouvrir la roue, puis relâcher pour
# coller. Un appui bref garde la roue ouverte : on choisit alors au clic.
#
# Exemples : "Mouse5" (bouton latéral avancer), "Mouse4", "MiddleClick",
#            "Ctrl+Shift+G", "Alt+Q", "F13"
trigger = "Mouse5"

# Hors d'une zone de texte :
#   "copy"        la roue s'ouvre, le GIF est copié (Ctrl+V pour le coller)
#   "passthrough" la roue ne s'ouvre pas, le bouton garde son rôle normal
#   "paste"       pas de détection, on colle toujours
outside_text = "copy"

# Langue de l'interface : "auto" (celle de Windows), "en" (anglais), "fr" (français)
language = "auto"
"#;

/// Émotions créées au premier lancement, dans la langue de Windows. Le
/// préfixe numérique fixe l'ordre autour de la roue (1 = en haut, puis sens
/// horaire) ; il n'est pas affiché.
const SAMPLE_EMOTIONS_EN: &[&str] = &[
    "1_😂 Laugh",
    "2_😍 Love",
    "3_🔥 Hype",
    "4_👍 OK",
    "5_🤔 Hmm",
    "6_😮 Surprise",
    "7_😡 Angry",
    "8_😭 Sad",
];

const SAMPLE_EMOTIONS_FR: &[&str] = &[
    "1_😂 Rire",
    "2_😍 Amour",
    "3_🔥 Hype",
    "4_👍 OK",
    "5_🤔 Hmm",
    "6_😮 Surprise",
    "7_😡 Colère",
    "8_😭 Triste",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouseButton {
    Middle,
    X1,
    X2,
}

#[derive(Clone, Debug)]
pub struct KeyTrigger {
    pub vk: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

#[derive(Clone, Debug)]
pub enum Trigger {
    Key(KeyTrigger),
    Mouse(MouseButton),
}

/// Que faire quand le curseur n'est pas dans une zone de texte.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutsideText {
    #[default]
    Copy,
    Passthrough,
    Paste,
}

#[derive(serde::Deserialize, Default)]
struct FileConfig {
    trigger: Option<String>,
    #[serde(default)]
    outside_text: OutsideText,
    #[serde(default)]
    language: Language,
}

pub struct Config {
    pub trigger: Trigger,
    pub trigger_text: String,
    pub outside_text: OutsideText,
    pub language: Language,
}

pub fn default_root() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").unwrap_or_else(|| ".".into());
    PathBuf::from(home).join("Emogif")
}

/// Crée la bibliothèque et sa configuration au premier lancement ; `true`
/// si elle vient d'être créée.
pub fn ensure_root(root: &Path) -> io::Result<bool> {
    let first_run = !root.exists();
    let french = lang::system_is_french();
    fs::create_dir_all(root)?;
    let toml = root.join("emogif.toml");
    if !toml.exists() {
        fs::write(&toml, if french { DEFAULT_TOML_FR } else { DEFAULT_TOML_EN })?;
    }
    if first_run {
        for name in if french { SAMPLE_EMOTIONS_FR } else { SAMPLE_EMOTIONS_EN } {
            fs::create_dir_all(root.join(name))?;
        }
    }
    Ok(first_run)
}

pub fn load(root: &Path) -> Config {
    let file: FileConfig = fs::read_to_string(root.join("emogif.toml"))
        .ok()
        .and_then(|s| match toml::from_str(&s) {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("emogif.toml invalide, valeurs par défaut utilisées : {e}");
                None
            }
        })
        .unwrap_or_default();
    let text = file.trigger.unwrap_or_else(|| DEFAULT_TRIGGER.into());
    match parse_trigger(&text) {
        Ok(trigger) => Config {
            trigger,
            trigger_text: text,
            outside_text: file.outside_text,
            language: file.language,
        },
        Err(e) => {
            log::warn!("Raccourci « {text} » invalide ({e}), « {DEFAULT_TRIGGER} » utilisé.");
            Config {
                trigger: parse_trigger(DEFAULT_TRIGGER).unwrap(),
                trigger_text: DEFAULT_TRIGGER.into(),
                outside_text: file.outside_text,
                language: file.language,
            }
        }
    }
}

pub fn parse_trigger(s: &str) -> Result<Trigger, String> {
    let mut kt = KeyTrigger {
        vk: 0,
        ctrl: false,
        shift: false,
        alt: false,
        win: false,
    };
    let mut key: Option<String> = None;
    for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => kt.ctrl = true,
            "shift" => kt.shift = true,
            "alt" => kt.alt = true,
            "win" | "windows" | "super" => kt.win = true,
            other => {
                if key.is_some() {
                    return Err("une seule touche principale autorisée".into());
                }
                key = Some(other.to_string());
            }
        }
    }
    let key = key.ok_or("aucune touche principale")?;
    let has_mods = kt.ctrl || kt.shift || kt.alt || kt.win;

    let mouse = match key.as_str() {
        "mouse4" | "xbutton1" => Some(MouseButton::X1),
        "mouse5" | "xbutton2" => Some(MouseButton::X2),
        "middleclick" | "mouse3" => Some(MouseButton::Middle),
        _ => None,
    };
    if let Some(b) = mouse {
        if has_mods {
            return Err("pas de modificateur avec un bouton de souris".into());
        }
        return Ok(Trigger::Mouse(b));
    }

    kt.vk = vk_from_name(&key).ok_or_else(|| format!("touche inconnue « {key} »"))?;
    Ok(Trigger::Key(kt))
}

fn vk_from_name(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase() as u32);
        }
        if c == '`' {
            return Some(0xC0);
        }
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&n)
    {
        return Some(0x70 + n - 1);
    }
    if let Some(hex) = name.strip_prefix("vk:") {
        return u32::from_str_radix(hex.trim_start_matches("0x"), 16).ok();
    }
    Some(match name {
        "space" => 0x20,
        "tab" => 0x09,
        "capslock" => 0x14,
        "insert" => 0x2D,
        "pause" => 0x13,
        "scrolllock" => 0x91,
        "backquote" => 0xC0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_triggers() {
        let Trigger::Key(k) = parse_trigger("Ctrl+Shift+G").unwrap() else {
            panic!()
        };
        assert_eq!(
            (k.vk, k.ctrl, k.shift, k.alt, k.win),
            (b'G' as u32, true, true, false, false)
        );
        let Trigger::Key(k) = parse_trigger("f13").unwrap() else {
            panic!()
        };
        assert_eq!(k.vk, 0x7C);
        assert!(matches!(parse_trigger("Mouse4"), Ok(Trigger::Mouse(MouseButton::X1))));
        assert!(parse_trigger("Ctrl+Mouse4").is_err());
        assert!(parse_trigger("Ctrl+Shift").is_err());
        assert!(parse_trigger("Ctrl+A+B").is_err());
    }

    #[test]
    fn default_toml_is_valid() {
        for text in [DEFAULT_TOML_EN, DEFAULT_TOML_FR] {
            let f: FileConfig = toml::from_str(text).unwrap();
            assert_eq!(f.trigger.as_deref(), Some(DEFAULT_TRIGGER));
            assert_eq!(f.outside_text, OutsideText::Copy);
            assert_eq!(f.language, Language::Auto);
        }
        let f: FileConfig = toml::from_str("outside_text = \"passthrough\"\nlanguage = \"fr\"").unwrap();
        assert_eq!(f.outside_text, OutsideText::Passthrough);
        assert_eq!(f.language, Language::Fr);
        let f: FileConfig = toml::from_str("").unwrap();
        assert_eq!(f.language, Language::Auto);
    }
}
