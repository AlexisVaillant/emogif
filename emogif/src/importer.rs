//! Ajout d'un GIF à une émotion depuis le presse-papier :
//! - un fichier copié dans l'Explorateur ;
//! - « Copier l'adresse de l'image » dans le navigateur (une URL) ;
//! - « Copier l'image » dans le navigateur (le HTML copié contient l'URL).
//!
//! Les URL sont téléchargées puis vérifiées : seuls les vrais GIFs entrent.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use windows::{
    Win32::{
        Foundation::HGLOBAL,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, Urlmon::URLDownloadToFileW},
            DataExchange::{CloseClipboard, GetClipboardData, RegisterClipboardFormatW},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{lang::tr, paste::open_clipboard};

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    File(PathBuf),
    Url(String),
}

impl Source {
    /// Pour le menu : « fichier rire.gif », « tenor.com ».
    pub fn describe(&self) -> String {
        match self {
            Source::File(p) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Source::Url(u) => u.split('/').nth(2).unwrap_or(u).to_string(),
        }
    }
}

/// Ce qui, dans le presse-papier, peut devenir un GIF de la bibliothèque.
pub fn from_clipboard() -> Option<Source> {
    open_clipboard().ok()?;
    let found = unsafe {
        let files = GetClipboardData(CF_HDROP).ok().and_then(|h| {
            let drop = HDROP(h.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            (0..n).find_map(|i| {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                let p = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
                p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("gif"))
                    .then_some(Source::File(p))
            })
        });
        let text = || {
            let bytes = read_global(CF_UNICODETEXT)?;
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            let s = String::from_utf16_lossy(&units);
            let s = s.trim();
            is_url(s).then(|| Source::Url(s.to_string()))
        };
        let html = || {
            let fmt = RegisterClipboardFormatW(w!("HTML Format"));
            let bytes = read_global(fmt)?;
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            img_src(&String::from_utf8_lossy(&bytes[..end])).map(Source::Url)
        };
        files.or_else(text).or_else(html)
    };
    unsafe {
        let _ = CloseClipboard();
    }
    found
}

/// Le presse-papier doit être ouvert.
unsafe fn read_global(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let h = GetClipboardData(fmt).ok()?;
        let hg = HGLOBAL(h.0);
        let ptr = GlobalLock(hg) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts(ptr, GlobalSize(hg)).to_vec();
        let _ = GlobalUnlock(hg);
        Some(data)
    }
}

fn is_url(s: &str) -> bool {
    (s.starts_with("https://") || s.starts_with("http://")) && !s.contains(char::is_whitespace)
}

/// Première image `<img src="...">` d'un fragment HTML copié.
fn img_src(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<img") {
        let tag_start = from + i;
        let tag_end = lower[tag_start..].find('>').map_or(lower.len(), |e| tag_start + e);
        let tag = &html[tag_start..tag_end];
        let tag_lower = &lower[tag_start..tag_end];
        if let Some(s) = tag_lower.find("src=") {
            let rest = &tag[s + 4..];
            let quote = rest.chars().next()?;
            let url = if quote == '"' || quote == '\'' {
                rest[1..].split(quote).next()?
            } else {
                rest.split(char::is_whitespace).next()?
            };
            let url = url.replace("&amp;", "&");
            if is_url(&url) {
                return Some(url);
            }
        }
        from = tag_end;
    }
    None
}

/// Format réel d'un fichier, d'après ses premiers octets.
fn sniff(head: &[u8]) -> &'static str {
    match head {
        [b'G', b'I', b'F', b'8', ..] => "GIF",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "WebP",
        [0x89, b'P', b'N', b'G', ..] => "PNG",
        [0xFF, 0xD8, ..] => "JPEG",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "MP4",
        [b'<', ..] => "HTML",
        _ => "?",
    }
}

/// Le format, tel qu'on le nomme dans un message.
fn describe_kind(kind: &str) -> &str {
    match kind {
        "HTML" => tr("a web page", "une page web"),
        "?" => tr("an unknown format", "un format inconnu"),
        k => k,
    }
}

/// Nom de fichier lisible tiré de l'URL, sinon horodaté.
fn name_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = percent_decode(path.rsplit('/').next().unwrap_or(""));
    let stem = last
        .strip_suffix(".gif")
        .or_else(|| last.strip_suffix(".GIF"))
        .unwrap_or(&last);
    let stem: String = stem
        .chars()
        .map(|c| {
            if r#"<>:"/\|?*"#.contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let generic = [
        "giphy", "tenor", "source", "image", "download", "media", "original", "raw",
    ];
    if stem.chars().count() < 3 || generic.contains(&stem.to_lowercase().as_str()) || stem.contains('.') {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("gif-{secs}.gif")
    } else {
        format!("{stem}.gif")
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `dir/nom.gif`, ou `dir/nom (2).gif` si déjà pris.
fn unique(dir: &Path, name: &str) -> PathBuf {
    let stem = name.strip_suffix(".gif").unwrap_or(name);
    let mut p = dir.join(name);
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).gif"));
        n += 1;
    }
    p
}

/// Ajoute le GIF au dossier d'émotion. Bloquant (téléchargement) : à
/// appeler hors du thread de la roue.
pub fn add(source: &Source, dir: &Path) -> Result<PathBuf, String> {
    match source {
        Source::File(src) => {
            let head = fs::read(src).map_err(|e| e.to_string())?;
            if sniff(&head) != "GIF" {
                let kind = describe_kind(sniff(&head));
                return Err(tr(
                    format!("this file is not a GIF ({kind})"),
                    format!("ce fichier n'est pas un GIF ({kind})"),
                ));
            }
            let name = src.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let dest = unique(dir, &name);
            fs::copy(src, &dest).map_err(|e| e.to_string())?;
            Ok(dest)
        }
        Source::Url(url) => {
            let part = dir.join(".emogif-download.part");
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                URLDownloadToFileW(
                    None,
                    PCWSTR(HSTRING::from(url.as_str()).as_ptr()),
                    PCWSTR(HSTRING::from(part.as_os_str()).as_ptr()),
                    0,
                    None,
                )
                .map_err(|e| {
                    tr(
                        format!("download failed: {}", e.message()),
                        format!("téléchargement impossible : {}", e.message()),
                    )
                })?;
            }
            let head = fs::read(&part).map_err(|e| e.to_string())?;
            let kind = sniff(&head);
            if kind != "GIF" {
                let _ = fs::remove_file(&part);
                let kind = describe_kind(kind);
                return Err(tr(
                    format!("this is not a GIF but {kind}"),
                    format!("ce n'est pas un GIF mais {kind}"),
                ));
            }
            let dest = unique(dir, &name_from_url(url));
            fs::rename(&part, &dest).map_err(|e| e.to_string())?;
            Ok(dest)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_image_url_in_copied_html() {
        let html = r#"Version:0.9
<html><body><!--StartFragment--><img alt="lol" src="https://media.tenor.com/abc/rire-fou.gif?x=1&amp;y=2"><!--EndFragment-->"#;
        assert_eq!(
            img_src(html).as_deref(),
            Some("https://media.tenor.com/abc/rire-fou.gif?x=1&y=2")
        );
        assert_eq!(
            img_src("<IMG SRC='http://a.b/c.gif'>").as_deref(),
            Some("http://a.b/c.gif")
        );
        assert_eq!(img_src("<img src=\"data:image/gif;base64,xx\">"), None);
    }

    #[test]
    fn names_files_from_urls() {
        assert_eq!(name_from_url("https://x.com/a/rire%20fou.gif?v=2"), "rire fou.gif");
        assert!(name_from_url("https://media.giphy.com/media/abc/giphy.gif").starts_with("gif-"));
        assert!(name_from_url("https://x.com/a/").starts_with("gif-"));
    }

    /// Vrai téléchargement : `cargo test --release -- --ignored`
    #[test]
    #[ignore]
    fn downloads_real_gif_and_rejects_others() {
        let dir = std::env::temp_dir().join("emogif-import-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let gif =
            Source::Url("https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif".into());
        let p = add(&gif, &dir).unwrap();
        assert_eq!(p.file_name().unwrap(), "Rotating_earth_(large).gif");
        assert!(crate::media::decode(&p, 64, true).is_ok());
        // Même GIF une 2e fois : nom unique.
        let p2 = add(&gif, &dir).unwrap();
        assert_eq!(p2.file_name().unwrap(), "Rotating_earth_(large) (2).gif");
        // Une image PNG est refusée et ne laisse rien derrière elle.
        let png = Source::Url(
            "https://upload.wikimedia.org/wikipedia/commons/4/47/PNG_transparency_demonstration_1.png".into(),
        );
        let err = add(&png, &dir).unwrap_err();
        assert!(err.contains("PNG"), "{err}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        // Un fichier local.
        let local = add(&Source::File(p.clone()), &dir).unwrap();
        assert_eq!(local.file_name().unwrap(), "Rotating_earth_(large) (3).gif");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sniffs_formats() {
        assert_eq!(sniff(b"GIF89a...."), "GIF");
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), "WebP");
        assert_eq!(sniff(b"<!doctype html>"), "HTML");
    }
}
