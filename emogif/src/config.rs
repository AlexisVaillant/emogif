//! Configuration: library folder and `emogif.toml` file.
//!
//! The Settings window (settings.rs) writes emogif.toml. It can also be
//! edited by hand: Emogif reloads it when it changes.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{
    lang::{self, Language, tr},
    library,
};

/// The "forward" side button: rarely used, unlike "back" (browser back) and
/// the middle click.
pub const DEFAULT_TRIGGER: &str = "Mouse5";

const FILE: &str = "emogif.toml";

/// An emotion created on first launch: its icon, its name in English and
/// French (the Windows language picks), and its GIFs, written to a folder of
/// that name in the library.
struct Sample {
    icon: &'static str,
    en: &'static str,
    fr: &'static str,
    gifs: &'static [(&'static str, &'static [u8])],
}

/// GIFs built into the exe: animated emoji from Noto Emoji Animation by
/// Google, CC BY 4.0, resized (see assets/samples/CREDITS.md).
macro_rules! gifs {
    ($($name:literal),+) => {
        &[$(($name, include_bytes!(concat!("../assets/samples/", $name)))),+]
    };
}

const SAMPLES: &[Sample] = &[
    Sample {
        icon: "😍",
        en: "Love",
        fr: "Amour",
        gifs: gifs!["heart-eyes.gif", "heart-face.gif", "red-heart.gif"],
    },
    Sample {
        icon: "🔥",
        en: "Hype",
        fr: "Hype",
        gifs: gifs!["fire.gif", "party-popper.gif", "partying-face.gif"],
    },
    Sample {
        icon: "👍",
        en: "OK",
        fr: "OK",
        gifs: gifs!["thumbs-up.gif", "ok-hand.gif", "clap.gif"],
    },
    Sample {
        icon: "🤔",
        en: "Hmm",
        fr: "Hmm",
        gifs: gifs!["thinking-face.gif", "raised-eyebrow.gif", "monocle.gif"],
    },
    Sample {
        icon: "👀",
        en: "Eyes",
        fr: "Regard",
        gifs: gifs!["eyes.gif", "smirk.gif", "peeking.gif"],
    },
    Sample {
        icon: "😵‍💫",
        en: "Confused",
        fr: "Perdu",
        gifs: gifs!["spiral-eyes.gif", "rolling-eyes.gif", "mind-blown.gif"],
    },
    Sample {
        icon: "😭",
        en: "Sad",
        fr: "Triste",
        gifs: gifs!["loudly-crying.gif", "cry.gif", "pleading.gif"],
    },
    Sample {
        icon: "😂",
        en: "Laugh",
        fr: "Rire",
        gifs: gifs!["joy.gif", "rofl.gif", "laughing.gif"],
    },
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

/// What to do when the caret is not in a text field.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutsideText {
    #[default]
    Copy,
    Passthrough,
    Paste,
}

impl OutsideText {
    /// Its value in emogif.toml.
    pub fn as_str(self) -> &'static str {
        match self {
            OutsideText::Copy => "copy",
            OutsideText::Passthrough => "passthrough",
            OutsideText::Paste => "paste",
        }
    }
}

/// An emotion of the wheel, as listed in emogif.toml.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct EmotionEntry {
    /// Shown under the icon; may be empty.
    #[serde(default)]
    pub name: String,
    /// An emoji, or the path of an image (see `library::Icon`); may be empty.
    #[serde(default)]
    pub icon: String,
    /// Folder of its GIFs.
    pub folder: PathBuf,
}

#[derive(serde::Deserialize, Default)]
struct FileConfig {
    trigger: Option<String>,
    #[serde(default)]
    outside_text: OutsideText,
    #[serde(default)]
    language: Language,
    library: Option<PathBuf>,
    /// Missing in files written before the Settings window.
    emotion: Option<Vec<EmotionEntry>>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub trigger: Trigger,
    pub trigger_text: String,
    pub outside_text: OutsideText,
    pub language: Language,
    /// Where new emotions get their folder; `None`: the library itself.
    pub library: Option<PathBuf>,
    /// Emotions of the wheel, in order: the first one at the top, then
    /// clockwise. Folders are absolute paths.
    pub emotions: Vec<EmotionEntry>,
}

impl Config {
    fn defaults() -> Config {
        Config {
            trigger: parse_trigger(DEFAULT_TRIGGER).expect("default trigger"),
            trigger_text: DEFAULT_TRIGGER.into(),
            outside_text: OutsideText::default(),
            language: Language::default(),
            library: None,
            emotions: Vec::new(),
        }
    }

    /// Folder where new emotions get their folder.
    pub fn library_dir(&self, root: &Path) -> PathBuf {
        self.library.clone().unwrap_or_else(|| root.to_path_buf())
    }
}

pub fn default_root() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").unwrap_or_else(|| ".".into());
    PathBuf::from(home).join("Emogif")
}

/// A path typed or saved relative to the library.
pub fn absolute(root: &Path, path: &Path) -> PathBuf {
    if path.is_relative() {
        root.join(path)
    } else {
        path.to_path_buf()
    }
}

/// Creates the library and its configuration on first launch; `true` if it
/// was just created.
pub fn ensure_root(root: &Path) -> io::Result<bool> {
    let first_run = !root.exists();
    fs::create_dir_all(root)?;
    if root.join(FILE).exists() {
        return Ok(first_run);
    }
    let emotions = if first_run {
        write_samples(root, lang::system_is_french())?
    } else {
        // The file was deleted: list the folders already there.
        library::scan(root)
    };
    save(
        root,
        &Config {
            emotions,
            ..Config::defaults()
        },
    )?;
    Ok(first_run)
}

/// Creates the sample emotions and their GIFs in a new library.
fn write_samples(root: &Path, french: bool) -> io::Result<Vec<EmotionEntry>> {
    let mut emotions = Vec::new();
    for sample in SAMPLES {
        let name = if french { sample.fr } else { sample.en };
        let folder = root.join(name);
        fs::create_dir_all(&folder)?;
        for (file, bytes) in sample.gifs {
            fs::write(folder.join(file), bytes)?;
        }
        emotions.push(EmotionEntry {
            name: name.to_string(),
            icon: sample.icon.to_string(),
            folder,
        });
    }
    Ok(emotions)
}

/// Files written before the Settings window have no list of emotions: they
/// were read from the folder names (`1_😂 Laugh`). Writes that list once,
/// so that the Settings window can edit it. An invalid file is left alone.
pub fn migrate(root: &Path) {
    let Ok(text) = fs::read_to_string(root.join(FILE)) else {
        return;
    };
    let Ok(file) = toml::from_str::<FileConfig>(&text) else {
        return;
    };
    if file.emotion.is_some() {
        return;
    }
    let cfg = from_file(file, root);
    match save(root, &cfg) {
        Ok(()) => log::info!(
            "emogif.toml: {} emotions listed from the folder names",
            cfg.emotions.len()
        ),
        Err(e) => log::warn!("Could not list the emotions in emogif.toml: {e}"),
    }
}

pub fn load(root: &Path) -> Config {
    let file: FileConfig = fs::read_to_string(root.join(FILE))
        .ok()
        .and_then(|s| match toml::from_str(&s) {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("Invalid emogif.toml, using defaults: {e}");
                None
            }
        })
        .unwrap_or_default();
    from_file(file, root)
}

fn from_file(file: FileConfig, root: &Path) -> Config {
    let text = file.trigger.unwrap_or_else(|| DEFAULT_TRIGGER.into());
    let (trigger, trigger_text) = match parse_trigger(&text) {
        Ok(trigger) => (trigger, text),
        Err(e) => {
            log::warn!("Invalid trigger \"{text}\" ({e}), using \"{DEFAULT_TRIGGER}\".");
            (
                parse_trigger(DEFAULT_TRIGGER).expect("default trigger"),
                DEFAULT_TRIGGER.into(),
            )
        }
    };
    let emotions = match file.emotion {
        Some(list) => list
            .into_iter()
            .map(|e| EmotionEntry {
                folder: absolute(root, &e.folder),
                ..e
            })
            .collect(),
        None => library::scan(root),
    };
    if emotions.len() > library::MAX_EMOTIONS {
        log::warn!(
            "{} emotions listed: only the first {} are shown.",
            emotions.len(),
            library::MAX_EMOTIONS
        );
    }
    Config {
        trigger,
        trigger_text,
        outside_text: file.outside_text,
        language: file.language,
        library: file.library.map(|p| absolute(root, &p)),
        emotions,
    }
}

/// Writes emogif.toml, with comments in the interface language. Folders
/// inside the library are written relative to it.
pub fn save(root: &Path, cfg: &Config) -> io::Result<()> {
    let tmp = root.join("emogif.toml.tmp");
    fs::write(&tmp, render(root, cfg))?;
    // Replaces the file in one step: never a half-written configuration.
    fs::rename(&tmp, root.join(FILE))
}

fn render(root: &Path, cfg: &Config) -> String {
    let relative = |p: &Path| {
        p.strip_prefix(root)
            .ok()
            .filter(|r| !r.as_os_str().is_empty())
            .unwrap_or(p)
            .display()
            .to_string()
    };
    let mut out = String::new();
    out.push_str(tr(
        "# Emogif — settings\n\
         #\n\
         # Changed by the Settings window (Emogif icon › Settings). You can also\n\
         # edit this file: Emogif reloads it when it changes.\n\
         \n\
         # Button or shortcut to HOLD to open the wheel, then release to paste.\n\
         # A short press keeps the wheel open: then pick with a click.\n\
         # Examples: \"Mouse5\" (forward side button), \"Mouse4\", \"MiddleClick\",\n\
         #           \"Ctrl+Shift+G\", \"Alt+Q\", \"F13\"\n",
        "# Emogif — configuration\n\
         #\n\
         # Modifiée par la fenêtre Paramètres (icône d'Emogif › Paramètres). Tu peux\n\
         # aussi éditer ce fichier : Emogif le recharge quand il change.\n\
         \n\
         # Bouton ou raccourci à MAINTENIR pour ouvrir la roue, puis relâcher pour\n\
         # coller. Un appui bref garde la roue ouverte : on choisit alors au clic.\n\
         # Exemples : \"Mouse5\" (bouton latéral avancer), \"Mouse4\", \"MiddleClick\",\n\
         #            \"Ctrl+Shift+G\", \"Alt+Q\", \"F13\"\n",
    ));
    out.push_str(&format!("trigger = {}\n\n", toml_string(&cfg.trigger_text)));
    out.push_str(tr(
        "# Outside a text field:\n\
         #   \"copy\"        the wheel opens, the GIF is copied (Ctrl+V to paste it)\n\
         #   \"passthrough\" the wheel does not open, the button keeps its normal role\n\
         #   \"paste\"       no detection, always paste\n",
        "# Hors d'une zone de texte :\n\
         #   \"copy\"        la roue s'ouvre, le GIF est copié (Ctrl+V pour le coller)\n\
         #   \"passthrough\" la roue ne s'ouvre pas, le bouton garde son rôle normal\n\
         #   \"paste\"       pas de détection, on colle toujours\n",
    ));
    out.push_str(&format!("outside_text = \"{}\"\n\n", cfg.outside_text.as_str()));
    out.push_str(tr(
        "# Interface language: \"auto\" (same as Windows), \"en\" (English), \"fr\" (French)\n",
        "# Langue de l'interface : \"auto\" (celle de Windows), \"en\" (anglais), \"fr\" (français)\n",
    ));
    out.push_str(&format!("language = \"{}\"\n\n", cfg.language.as_str()));
    out.push_str(tr(
        "# Folder where new emotions get their folder (default: this folder).\n",
        "# Dossier où les nouvelles émotions reçoivent leur dossier (par défaut : ce dossier).\n",
    ));
    match &cfg.library {
        Some(dir) => out.push_str(&format!("library = {}\n\n", toml_string(&dir.display().to_string()))),
        None => out.push_str("# library = 'D:\\GIFs'\n\n"),
    }
    out.push_str(tr(
        "# Emotions of the wheel, in order: the first one at the top, then\n\
         # clockwise (8 at most).\n\
         #   name    shown under the icon\n\
         #   icon    an emoji, or the path of an image (PNG, ICO, JPG, BMP, GIF)\n\
         #   folder  folder of its GIFs (relative to this folder, or a full path)\n",
        "# Émotions de la roue, dans l'ordre : la première en haut, puis dans le\n\
         # sens des aiguilles d'une montre (8 au maximum).\n\
         #   name    affiché sous l'icône\n\
         #   icon    un emoji, ou le chemin d'une image (PNG, ICO, JPG, BMP, GIF)\n\
         #   folder  dossier de ses GIFs (relatif à ce dossier, ou chemin complet)\n",
    ));
    if cfg.emotions.is_empty() {
        out.push_str("emotion = []\n");
    }
    for e in &cfg.emotions {
        out.push_str(&format!(
            "\n[[emotion]]\nname = {}\nicon = {}\nfolder = {}\n",
            toml_string(&e.name),
            toml_string(&e.icon),
            toml_string(&relative(&e.folder)),
        ));
    }
    out
}

/// A TOML string: literal ('...') for Windows paths, which then keep their
/// backslashes as they are, basic ("...") otherwise.
fn toml_string(s: &str) -> String {
    if s.contains('\\') && !s.contains('\'') && !s.chars().any(char::is_control) {
        return format!("'{s}'");
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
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
                    return Err("only one main key is allowed".into());
                }
                key = Some(other.to_string());
            }
        }
    }
    let key = key.ok_or("no main key")?;
    let has_mods = kt.ctrl || kt.shift || kt.alt || kt.win;

    let mouse = match key.as_str() {
        "mouse4" | "xbutton1" => Some(MouseButton::X1),
        "mouse5" | "xbutton2" => Some(MouseButton::X2),
        "middleclick" | "mouse3" => Some(MouseButton::Middle),
        _ => None,
    };
    if let Some(b) = mouse {
        if has_mods {
            return Err("modifiers cannot be combined with a mouse button".into());
        }
        return Ok(Trigger::Mouse(b));
    }

    kt.vk = vk_from_name(&key).ok_or_else(|| format!("unknown key \"{key}\""))?;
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
    fn writes_the_samples() {
        let root = std::env::temp_dir().join(format!("emogif-test-{}-samples", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let emotions = write_samples(&root, true).unwrap();
        assert_eq!(emotions.len(), library::MAX_EMOTIONS);
        assert_eq!(emotions[0].name, "Amour");
        for e in &library::load(&emotions, &root) {
            assert_eq!(e.gifs.len(), 3, "{}", e.folder.display());
            for gif in &e.gifs {
                let frames = crate::media::decode(gif, 160, false).unwrap();
                assert!(frames.len() > 5, "{}", gif.display());
                assert_eq!((frames[0].w, frames[0].h), (160, 160));
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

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
    fn reads_older_files() {
        let f: FileConfig = toml::from_str("outside_text = \"passthrough\"\nlanguage = \"fr\"").unwrap();
        assert_eq!(f.outside_text, OutsideText::Passthrough);
        assert_eq!(f.language, Language::Fr);
        assert!(f.emotion.is_none());
        let f: FileConfig = toml::from_str("").unwrap();
        assert_eq!(f.language, Language::Auto);
    }

    #[test]
    fn toml_strings_round_trip() {
        for s in ["😂", "", "say \"hi\"", r"C:\GIFs\Laugh", r"C:\it's\here", "tab\there"] {
            let v: toml::Table = toml::from_str(&format!("v = {}", toml_string(s))).unwrap();
            assert_eq!(v["v"].as_str(), Some(s));
        }
        assert_eq!(toml_string(r"C:\GIFs"), r"'C:\GIFs'");
    }

    #[test]
    fn saved_settings_read_back() {
        let root = Path::new(r"C:\Users\me\Emogif");
        let cfg = Config {
            trigger: parse_trigger("Ctrl+Shift+G").unwrap(),
            trigger_text: "Ctrl+Shift+G".into(),
            outside_text: OutsideText::Paste,
            language: Language::Fr,
            library: Some(r"D:\GIFs".into()),
            emotions: vec![
                EmotionEntry {
                    name: "Laugh".into(),
                    icon: "😂".into(),
                    folder: root.join("1_😂 Laugh"),
                },
                EmotionEntry {
                    name: "Cats \"meow\"".into(),
                    icon: r"D:\icons\cat.png".into(),
                    folder: r"E:\Cats".into(),
                },
            ],
        };
        for french in [false, true] {
            lang::set(if french { Language::Fr } else { Language::En });
            let text = render(root, &cfg);
            assert!(text.contains("folder = \"1_😂 Laugh\""), "{text}");
            let back = from_file(toml::from_str(&text).unwrap(), root);
            assert_eq!(back.trigger_text, cfg.trigger_text);
            assert_eq!(back.outside_text, cfg.outside_text);
            assert_eq!(back.language, cfg.language);
            assert_eq!(back.library, cfg.library);
            assert_eq!(back.emotions, cfg.emotions);
        }
        let none = Config {
            library: None,
            emotions: Vec::new(),
            ..cfg
        };
        let file: FileConfig = toml::from_str(&render(root, &none)).unwrap();
        assert_eq!(file.emotion, Some(Vec::new()), "an empty list is still a list");
        assert_eq!(file.library, None);
    }
}
