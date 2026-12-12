//! Dernier GIF utilisé par émotion, dans `<bibliothèque>/.emogif/recent.toml`.
//! Relâcher directement sur une émotion colle ce GIF.

use std::{collections::BTreeMap, fs, path::Path};

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub struct Recent {
    /// nom du dossier d'émotion → nom du fichier GIF
    #[serde(default)]
    recent: BTreeMap<String, String>,
}

fn file(root: &Path) -> std::path::PathBuf {
    root.join(".emogif").join("recent.toml")
}

impl Recent {
    pub fn load(root: &Path) -> Self {
        fs::read_to_string(file(root))
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn get(&self, emotion_dir: &str) -> Option<&str> {
        self.recent.get(emotion_dir).map(String::as_str)
    }

    pub fn set(&mut self, root: &Path, emotion_dir: &str, gif_name: &str) {
        self.recent.insert(emotion_dir.to_string(), gif_name.to_string());
        let path = file(root);
        let result = fs::create_dir_all(path.parent().unwrap())
            .and_then(|_| fs::write(&path, toml::to_string(self).unwrap_or_default()));
        if let Err(e) = result {
            log::warn!("Impossible d'enregistrer {} : {e}", path.display());
        }
    }
}
