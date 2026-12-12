//! The emotions of the wheel and their GIFs.
//!
//! The emotions are listed in emogif.toml (config.rs): a name, an icon and a
//! folder each. Before the Settings window, they were read from the folder
//! names (`[N_]<emoji> <label>`, e.g. `1_😂 Laugh`, the number setting the
//! order): `scan` still reads them that way, to convert a library once.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::config::EmotionEntry;

pub const MAX_EMOTIONS: usize = 8;
/// GIFs per page of the ring; the mouse wheel changes page.
pub const PAGE_SIZE: usize = 8;
/// Images an icon can be (Windows decodes them: see `media::load_image`).
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "ico", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"];

/// What is drawn on an emotion's sector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    None,
    Emoji(String),
    Image(PathBuf),
}

impl Icon {
    /// The icon of emogif.toml: the path of an image (recognized by its
    /// extension, relative to `root` or full), otherwise an emoji.
    pub fn parse(text: &str, root: &Path) -> Icon {
        let text = text.trim();
        if text.is_empty() {
            return Icon::None;
        }
        let path = Path::new(text);
        let image = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)));
        if image {
            Icon::Image(root.join(path))
        } else {
            Icon::Emoji(text.to_string())
        }
    }
}

#[derive(Clone, Debug)]
pub struct Emotion {
    /// Folder of its GIFs.
    pub folder: PathBuf,
    pub emoji: Option<String>,
    /// Image drawn instead of an emoji.
    pub image: Option<PathBuf>,
    pub label: String,
    pub gifs: Vec<PathBuf>,
}

impl Emotion {
    /// Key of its last used GIF (recent.rs).
    pub fn key(&self) -> String {
        self.folder.to_string_lossy().into_owned()
    }

    pub fn page_count(&self) -> usize {
        self.gifs.len().div_ceil(PAGE_SIZE).max(1)
    }

    pub fn page(&self, page: usize) -> &[PathBuf] {
        self.gifs.chunks(PAGE_SIZE).nth(page).unwrap_or(&[])
    }

    pub fn title(&self) -> String {
        if !self.label.is_empty() {
            return self.label.clone();
        }
        if let Some(emoji) = &self.emoji {
            return emoji.clone();
        }
        self.folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// The emotions listed in emogif.toml, with the GIFs of their folders.
pub fn load(entries: &[EmotionEntry], root: &Path) -> Vec<Emotion> {
    entries
        .iter()
        .take(MAX_EMOTIONS)
        .map(|e| {
            let (emoji, image) = match Icon::parse(&e.icon, root) {
                Icon::None => (None, None),
                Icon::Emoji(emoji) => (Some(emoji), None),
                Icon::Image(path) => (None, Some(path)),
            };
            Emotion {
                folder: e.folder.clone(),
                emoji,
                image,
                label: e.name.trim().to_string(),
                gifs: list_gifs(&e.folder),
            }
        })
        .collect()
}

/// Emotions named the old way: one folder per emotion in `root`, numbered
/// folders first (by number), then the others by name.
pub fn scan(root: &Path) -> Vec<EmotionEntry> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<(Option<u32>, String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let (order, rest) = split_order(&name);
            Some((order, rest.to_lowercase(), e.path()))
        })
        .collect();
    dirs.sort_by(|a, b| (a.0.unwrap_or(u32::MAX), &a.1).cmp(&(b.0.unwrap_or(u32::MAX), &b.1)));
    if dirs.len() > MAX_EMOTIONS {
        log::warn!(
            "{} emotion folders found: only the first {MAX_EMOTIONS} are kept.",
            dirs.len()
        );
        dirs.truncate(MAX_EMOTIONS);
    }
    dirs.into_iter()
        .map(|(_, _, folder)| {
            let (name, icon) = describe_folder(&folder.file_name().unwrap_or_default().to_string_lossy());
            EmotionEntry { name, icon, folder }
        })
        .collect()
}

/// Name and icon suggested by a folder name: `"1_😂 Laugh"` →
/// `("Laugh", "😂")`, `"Cats"` → `("Cats", "")`.
pub fn describe_folder(folder_name: &str) -> (String, String) {
    let (emoji, label) = parse_name(split_order(folder_name).1);
    (label, emoji.unwrap_or_default())
}

/// `"12_😂 Laugh"` → `(Some(12), "😂 Laugh")`
fn split_order(name: &str) -> (Option<u32>, &str) {
    let digits = name.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &name[digits..];
        if let Some(sep) = rest.chars().next().filter(|c| matches!(c, '_' | '-' | '.' | ' ')) {
            return (name[..digits].parse().ok(), &rest[sep.len_utf8()..]);
        }
    }
    (None, name)
}

/// `"😂 Laugh"` → `(Some("😂"), "Laugh")`; `"Laugh"` → `(None, "Laugh")`
fn parse_name(name: &str) -> (Option<String>, String) {
    let name = name.trim();
    let is_symbol = |s: &str| !s.is_empty() && s.chars().all(|c| !c.is_alphanumeric());
    if let Some((first, rest)) = name.split_once(' ')
        && is_symbol(first)
        && !rest.trim().is_empty()
    {
        return (Some(first.to_string()), rest.trim().to_string());
    }
    if is_symbol(name) {
        return (Some(name.to_string()), String::new());
    }
    (None, name.to_string())
}

fn list_gifs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut gifs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")))
        .collect();
    gifs.sort_by_key(|p| natural_key(&p.file_stem().unwrap_or_default().to_string_lossy()));
    gifs
}

/// "Natural" sort key: `laugh 2` before `laugh 10`, case-insensitive.
fn natural_key(name: &str) -> Vec<(u8, u64, String)> {
    let mut key = Vec::new();
    let mut chars = name.chars().peekable();
    while let Some(&c) = chars.peek() {
        let digit = c.is_ascii_digit();
        let mut run = String::new();
        while let Some(&c) = chars.peek().filter(|c| c.is_ascii_digit() == digit) {
            run.push(c);
            chars.next();
        }
        key.push(if digit {
            (0, run.parse().unwrap_or(u64::MAX), String::new())
        } else {
            (1, 0, run.to_lowercase())
        });
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_folder_names() {
        assert_eq!(split_order("1_😂 Laugh"), (Some(1), "😂 Laugh"));
        assert_eq!(split_order("Laugh"), (None, "Laugh"));
        assert_eq!(split_order("2024 memories"), (Some(2024), "memories"));
        assert_eq!(parse_name("😂 Laugh"), (Some("😂".into()), "Laugh".into()));
        assert_eq!(parse_name("👍🏽 OK top"), (Some("👍🏽".into()), "OK top".into()));
        assert_eq!(parse_name("Laugh hard"), (None, "Laugh hard".into()));
        assert_eq!(parse_name("🔥"), (Some("🔥".into()), String::new()));
    }

    #[test]
    fn describes_old_folder_names() {
        assert_eq!(describe_folder("1_😂 Laugh"), ("Laugh".into(), "😂".into()));
        assert_eq!(describe_folder("Cats"), ("Cats".into(), String::new()));
        assert_eq!(describe_folder("3_🔥"), (String::new(), "🔥".into()));
    }

    #[test]
    fn parses_icons() {
        let root = Path::new(r"C:\Emogif");
        assert_eq!(Icon::parse("  ", root), Icon::None);
        assert_eq!(Icon::parse("😂", root), Icon::Emoji("😂".into()));
        assert_eq!(Icon::parse("¯\\_(ツ)_/¯", root), Icon::Emoji("¯\\_(ツ)_/¯".into()));
        assert_eq!(
            Icon::parse(r"D:\icons\cat.PNG", root),
            Icon::Image(r"D:\icons\cat.PNG".into())
        );
        assert_eq!(Icon::parse("cat.ico", root), Icon::Image(root.join("cat.ico")));
    }

    #[test]
    fn sorts_naturally() {
        let mut v = vec!["laugh 10", "Laugh 2", "demo-2", "demo", "a"];
        v.sort_by_key(|s| natural_key(s));
        assert_eq!(v, ["a", "demo", "demo-2", "Laugh 2", "laugh 10"]);
    }
}
