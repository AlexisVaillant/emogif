//! Lecture de la bibliothèque : un dossier par émotion, des GIFs dedans.
//!
//! Nom de dossier : `[N_]<emoji> <libellé>`, par ex. `1_😂 Rire`.
//! Le préfixe numérique (facultatif) fixe l'ordre et n'est pas affiché.

use std::{fs, path::Path, path::PathBuf};

pub const MAX_EMOTIONS: usize = 8;
/// GIFs par page de la couronne ; la molette change de page.
pub const PAGE_SIZE: usize = 8;

#[derive(Clone, Debug)]
pub struct Emotion {
    /// Nom du dossier, clé stable (dernier GIF utilisé...).
    pub dir_name: String,
    pub emoji: Option<String>,
    pub label: String,
    pub gifs: Vec<PathBuf>,
}

impl Emotion {
    pub fn page_count(&self) -> usize {
        self.gifs.len().div_ceil(PAGE_SIZE).max(1)
    }

    pub fn page(&self, page: usize) -> &[PathBuf] {
        self.gifs.chunks(PAGE_SIZE).nth(page).unwrap_or(&[])
    }

    pub fn title(&self) -> String {
        if self.label.is_empty() {
            self.emoji.clone().unwrap_or_default()
        } else {
            self.label.clone()
        }
    }
}

pub fn load(root: &Path) -> Vec<Emotion> {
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
    // Dossiers numérotés d'abord (par numéro), puis les autres par nom.
    dirs.sort_by(|a, b| (a.0.unwrap_or(u32::MAX), &a.1).cmp(&(b.0.unwrap_or(u32::MAX), &b.1)));

    if dirs.len() > MAX_EMOTIONS {
        log::warn!(
            "{} émotions trouvées : seules les {MAX_EMOTIONS} premières sont affichées pour l'instant.",
            dirs.len()
        );
        dirs.truncate(MAX_EMOTIONS);
    }

    dirs.into_iter()
        .map(|(_, _, path)| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let (emoji, label) = parse_name(split_order(&name).1);
            Emotion {
                emoji,
                label,
                gifs: list_gifs(&path),
                dir_name: name,
            }
        })
        .collect()
}

/// `"12_😂 Rire"` → `(Some(12), "😂 Rire")`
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

/// `"😂 Rire"` → `(Some("😂"), "Rire")` ; `"Rire"` → `(None, "Rire")`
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

/// Clé de tri « naturel » : `rire 2` avant `rire 10`, sans tenir compte de
/// la casse.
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
        assert_eq!(split_order("1_😂 Rire"), (Some(1), "😂 Rire"));
        assert_eq!(split_order("Rire"), (None, "Rire"));
        assert_eq!(split_order("2024 souvenirs"), (Some(2024), "souvenirs"));
        assert_eq!(parse_name("😂 Rire"), (Some("😂".into()), "Rire".into()));
        assert_eq!(parse_name("👍🏽 OK top"), (Some("👍🏽".into()), "OK top".into()));
        assert_eq!(parse_name("Rire fort"), (None, "Rire fort".into()));
        assert_eq!(parse_name("🔥"), (Some("🔥".into()), String::new()));
    }

    #[test]
    fn sorts_naturally() {
        let mut v = vec!["rire 10", "Rire 2", "demo-2", "demo", "a"];
        v.sort_by_key(|s| natural_key(s));
        assert_eq!(v, ["a", "demo", "demo-2", "Rire 2", "rire 10"]);
    }
}
